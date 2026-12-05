import Combine
import Foundation
import ImageIO
import SwiftUI
import Vision

struct VisionObject: Identifiable, Codable {
    let id: String
    let x: Double
    let y: Double
    let width: Double
    let height: Double
    let label: String
    let confidence: Double
    let color: String

    var colorValue: Color {
        switch color.lowercased() {
        case "green": return .green
        case "yellow": return .yellow
        case "red": return .red
        default: return .purple
        }
    }
}

// Detecta personas (cuerpo completo o parcial: sentadas, solo cabeza) leyendo un
// pipe MJPEG de ffmpeg directo a la cámara. go2rtc no transcodifica H264/H265 a
// JPEG, así que no se puede usar api/stream.mjpeg para estas cámaras.
final class VisionDetector: ObservableObject {
    @Published private(set) var detectedObjects: [VisionObject] = []
    @Published private(set) var frameSize: CGSize?

    private var pollTask: Task<Void, Never>?

    func start(rtspURL: String) {
        stop()
        pollTask = Task.detached(priority: .userInitiated) { [weak self] in
            guard let self else { return }
            var buffer = Data()
            while !Task.isCancelled {
                buffer.removeAll(keepingCapacity: true)
                let process = Process()
                var env = ProcessInfo.processInfo.environment
                let extraPath = "/opt/homebrew/bin:/usr/local/bin"
                env["PATH"] = env["PATH"].map { "\(extraPath):\($0)" } ?? extraPath
                process.environment = env
                process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
                process.arguments = [
                    "ffmpeg", "-hide_banner", "-loglevel", "error",
                    "-rtsp_transport", "tcp",
                    "-i", rtspURL,
                    "-an", "-sn", "-map", "0:v:0",
                    "-f", "mjpeg", "-q:v", "3", "-r", "5",
                    "pipe:1"
                ]
                let out = Pipe()
                process.standardOutput = out
                process.standardError = Pipe()
                do {
                    try process.run()
                } catch {
                    try? await Task.sleep(nanoseconds: 1_000_000_000)
                    continue
                }

                let handle = out.fileHandleForReading
                var lastDetect = Date.distantPast
                while !Task.isCancelled {
                    let chunk = handle.availableData
                    guard !chunk.isEmpty else { break }
                    buffer.append(chunk)
                    while !Task.isCancelled, let cg = Self.extractFrame(from: &buffer) {
                        guard Date().timeIntervalSince(lastDetect) >= 0.2 else { continue }
                        lastDetect = Date()
                        let size = CGSize(width: cg.width, height: cg.height)
                        let objects = self.humanBoxes(in: cg).enumerated().map { i, hit in
                            VisionObject(
                                id: "persona\(i)",
                                x: hit.rect.origin.x,
                                y: hit.rect.origin.y,
                                width: hit.rect.size.width,
                                height: hit.rect.size.height,
                                label: "persona",
                                confidence: hit.confidence,
                                color: "green"
                            )
                        }
                        await MainActor.run {
                            withAnimation(.spring(response: 0.1, dampingFraction: 0.8)) {
                                self.detectedObjects = objects
                            }
                            self.frameSize = size
                        }
                    }
                    if buffer.count > 4_000_000 { buffer.removeAll(keepingCapacity: true) }
                }
                process.terminate()
                try? await Task.sleep(nanoseconds: 1_000_000_000)
            }
        }
    }

    func stop() {
        pollTask?.cancel()
        pollTask = nil
        detectedObjects = []
        frameSize = nil
        previousRects = []
    }

    // Extrae un JPEG crudo del pipe: FFD8...FFD9. ffmpeg rellena los bytes 0xFF,
    // así que FFD9 solo aparece como marcador final de imagen.
    private static func extractFrame(from buffer: inout Data) -> CGImage? {
        let bytes = [UInt8](buffer)
        guard let soi = index(of: [0xFF, 0xD8], in: bytes) else { return nil }
        guard let eoi = index(of: [0xFF, 0xD9], in: bytes, from: soi + 2) else { return nil }
        let jpeg = Data(bytes[soi...(eoi + 1)])
        buffer.removeFirst(eoi + 2)
        guard let source = CGImageSourceCreateWithData(jpeg as CFData, nil) else { return nil }
        return CGImageSourceCreateImageAtIndex(source, 0, nil)
    }

    private static func index(of needle: [UInt8], in haystack: [UInt8], from start: Int = 0) -> Int? {
        guard start >= 0, haystack.count - start >= needle.count else { return nil }
        for i in start...(haystack.count - needle.count) where haystack[i] == needle[0] {
            var match = true
            for j in 1..<needle.count where haystack[i + j] != needle[j] {
                match = false
                break
            }
            if match { return i }
        }
        return nil
    }

    // Cajas del frame anterior: se mantienen unas decenas de fotogramas si no
    // reaparecen, para que ninguna persona detectada parpadee.
    private var previousRects: [(rect: CGRect, confidence: Double)] = []

    private func humanBoxes(in cg: CGImage) -> [(rect: CGRect, confidence: Double)] {
        let handler = VNImageRequestHandler(cgImage: cg, options: [:])
        var results: [(rect: CGRect, confidence: Double)] = []

        // Postura: el detector más fiable de varias personas a la vez.
        let pose = VNDetectHumanBodyPoseRequest()
        try? handler.perform([pose])
        for obs in (pose.results ?? []).filter({ $0.confidence > 0.5 }) {
            guard let points = try? obs.recognizedPoints(.all) else { continue }
            let joints = points.values.filter { $0.confidence > 0.15 }
            guard joints.count >= 2 else { continue }
            let xs = joints.map { Double($0.location.x) }
            let ys = joints.map { Double($0.location.y) }
            let rect = CGRect(x: xs.min()!, y: 1 - ys.max()!,
                              width: xs.max()! - xs.min()!, height: ys.max()! - ys.min()!)
            // Padding para incluir la cabeza y algo de margen alrededor de las articulaciones.
            let padX = rect.width * 0.1
            let padY = rect.height * 0.15
            let padded = CGRect(x: max(0, rect.minX - padX), y: max(0, rect.minY - padY),
                                width: rect.width + padX * 2, height: rect.height + padY * 2)
            append(box: padded, confidence: Double(obs.confidence), to: &results)
        }

        // Cuerpo completo: respaldo.
        let humans = VNDetectHumanRectanglesRequest()
        try? handler.perform([humans])
        for obs in (humans.results ?? []).filter({ $0.confidence > 0.15 }) {
            append(box: obs.boundingBox, confidence: Double(obs.confidence), to: &results)
        }

        // Rostros: captura "solo cabezas".
        let faces = VNDetectFaceRectanglesRequest()
        try? handler.perform([faces])
        for obs in (faces.results ?? []).filter({ $0.confidence > 0.4 }) {
            append(box: obs.boundingBox, confidence: Double(obs.confidence), to: &results)
        }

        // Persistencia temporal: conserva cajas previas no re-detectadas con confianza decreciente.
        for (prev, conf) in previousRects where !results.contains(where: { Self.overlap(prev, $0.rect) > 0.3 }) {
            let faded = conf * 0.85
            if faded > 0.3 { results.append((rect: prev, confidence: faded)) }
        }
        results.sort { $0.rect.minX < $1.rect.minX }
        previousRects = results
        return results
    }

    private static func overlap(_ a: CGRect, _ b: CGRect) -> CGFloat {
        let inter = a.intersection(b)
        let interArea = inter.width * inter.height
        let minArea = min(a.width * a.height, b.width * b.height)
        return minArea > 0 ? interArea / minArea : 0
    }

    // Convierte a coordenadas con origen arriba-izquierda y omite cajas anidadas.
    private func append(box bb: CGRect, confidence: Double, to results: inout [(rect: CGRect, confidence: Double)]) {
        let rect = CGRect(x: bb.origin.x, y: 1 - bb.origin.y - bb.height, width: bb.width, height: bb.height)
        let center = CGPoint(x: rect.midX, y: rect.midY)
        guard !results.contains(where: { $0.rect.insetBy(dx: -5, dy: -5).contains(center) }) else { return }
        results.append((rect: rect, confidence: confidence))
    }
}
