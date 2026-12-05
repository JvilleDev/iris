import AppKit
import Foundation
import Network

final class Go2RTCManager: ObservableObject {
    @Published var status = "detenido"
    @Published private(set) var isReady = false

    private var process: Process?
    private var shouldRun = false
    private var logTailTask: Task<Void, Never>?
    private let log: EventLog
    private let base = URL(string: "http://127.0.0.1:1984")!

    init(log: EventLog) {
        self.log = log
        NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { [weak self] _ in
            self?.stopEngine()
        }
    }

    private static var appSupportDir: URL {
        let dir = FileManager.default
            .urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Iris", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private static var configURL: URL { appSupportDir.appendingPathComponent("go2rtc.yaml") }

    private static var engineBinaryURL: URL { appSupportDir.appendingPathComponent("go2rtc") }

    private static var logURL: URL { appSupportDir.appendingPathComponent("go2rtc.log") }

    private func killStaleEngines() {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/pkill")
        p.arguments = ["-9", "-f", "Application Support/Iris/go2rtc"]
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        try? p.run()
        Thread.sleep(forTimeInterval: 0.4)
    }

    func startEngine() {
        guard process == nil else { return }
        killStaleEngines()

        let binaryURL = Self.engineBinaryURL
        if !FileManager.default.fileExists(atPath: binaryURL.path),
           let bundled = Bundle.main.path(forResource: "go2rtc", ofType: nil) {
            try? FileManager.default.copyItem(at: URL(fileURLWithPath: bundled), to: binaryURL)
        }
        guard FileManager.default.fileExists(atPath: binaryURL.path) else {
            status = "binario go2rtc no encontrado"
            log.add(.error, "binario go2rtc no encontrado")
            return
        }
        try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: binaryURL.path)

        let config = """
        api:
          listen: "127.0.0.1:1984"
        rtsp:
          listen: "127.0.0.1:8554"
        """
        if !FileManager.default.fileExists(atPath: Self.configURL.path) {
            try? config.write(to: Self.configURL, atomically: true, encoding: .utf8)
        }

        let p = Process()
        p.executableURL = binaryURL
        p.arguments = ["-c", Self.configURL.path]
        var env = ProcessInfo.processInfo.environment
        let extraPath = "/opt/homebrew/bin:/usr/local/bin"
        env["PATH"] = env["PATH"].map { "\(extraPath):\($0)" } ?? extraPath
        p.environment = env
        FileManager.default.createFile(atPath: Self.logURL.path, contents: nil)
        if let handle = try? FileHandle(forWritingTo: Self.logURL) {
            p.standardOutput = handle
            p.standardError = handle
        }
        p.terminationHandler = { [weak self] _ in
            Task { @MainActor in
                self?.process = nil
                guard self?.shouldRun == true else { return }
                self?.log.add(.warning, "motor caído, relanzando…")
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                self?.startEngine()
            }
        }
        do {
            try p.run()
            process = p
            shouldRun = true
            status = "iniciando…"
            log.add(.info, "motor go2rtc iniciado")
            startLogWatcher()
        } catch {
            status = "error: \(error.localizedDescription)"
            log.add(.error, "no se pudo arrancar go2rtc: \(error.localizedDescription)")
        }
    }

    private func startLogWatcher() {
        logTailTask?.cancel()
        logTailTask = Task { @MainActor in
            var offset = 0
            var lastEmitted: String?
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                readNewEngineLogLines(offset: &offset, lastEmitted: &lastEmitted)
            }
        }
    }

    @MainActor
    private func readNewEngineLogLines(offset: inout Int, lastEmitted: inout String?) {
        guard let handle = try? FileHandle(forReadingFrom: Self.logURL) else { return }
        defer { try? handle.close() }
        handle.seek(toFileOffset: UInt64(offset))
        let data = handle.readDataToEndOfFile()
        offset += data.count
        guard let text = String(data: data, encoding: .utf8) else { return }
        for line in text.split(separator: "\n") {
            let level: EventLevel
            if line.contains(" ERR ") || line.contains(" FTL ") {
                level = .error
            } else if line.contains(" WRN ") {
                level = .warning
            } else {
                continue
            }
            var message = String(line)
            if let range = line.range(of: "> ") {
                message = String(line[range.upperBound...])
            }
            message = message.replacingOccurrences(of: "error=", with: "")
                .trimmingCharacters(in: CharacterSet(charactersIn: "\""))
            guard message != lastEmitted else { continue }
            lastEmitted = message
            log.add(level, "go2rtc: \(friendly(message))")
        }
    }

    private func friendly(_ raw: String) -> String {
        let m = raw.lowercased()
        if m.contains("wrong user/pass") { return "credenciales rechazadas por la cámara/NVR" }
        if m.contains("wrong response on describe") { return "la cámara/NVR no responde a RTSP (¿colgada o reiniciada?)" }
        if m.contains("no route to host") { return "no se alcanza la cámara (problema de red)" }
        if m.contains("connection refused") { return "la cámara rechaza la conexión" }
        if m.contains("timeout") { return "la cámara tarda demasiado en responder" }
        return raw
    }

    @MainActor
    func ensureReady() async -> Bool {
        startEngine()
        let streamsURL = base.appendingPathComponent("api/streams")

        // 1. Probar en silencio la apertura del socket TCP 127.0.0.1:1984 sin provocar logs de error en URLSession
        var socketReady = false
        for _ in 0..<30 {
            if await checkLocalSocketOpen(port: 1984) {
                socketReady = true
                break
            }
            try? await Task.sleep(nanoseconds: 150_000_000)
        }

        guard socketReady else {
            isReady = false
            log.add(.error, "API go2rtc no disponible en 127.0.0.1:1984")
            return false
        }

        // 2. Con el socket abierto y listo, realizar la verificación HTTP
        for _ in 0..<10 {
            if (try? await URLSession.shared.data(from: streamsURL)) != nil {
                isReady = true
                return true
            }
            try? await Task.sleep(nanoseconds: 100_000_000)
        }
        isReady = false
        log.add(.error, "API go2rtc no responde peticiones HTTP")
        return false
    }

    private func checkLocalSocketOpen(port: UInt16) async -> Bool {
        let host = NWEndpoint.Host("127.0.0.1")
        let nwPort = NWEndpoint.Port(integerLiteral: port)
        let connection = NWConnection(host: host, port: nwPort, using: .tcp)

        return await withCheckedContinuation { continuation in
            var responded = false
            let queue = DispatchQueue(label: "go2rtc-check-socket")

            connection.stateUpdateHandler = { state in
                guard !responded else { return }
                switch state {
                case .ready:
                    responded = true
                    connection.cancel()
                    continuation.resume(returning: true)
                case .failed, .cancelled:
                    responded = true
                    continuation.resume(returning: false)
                default:
                    break
                }
            }

            connection.start(queue: queue)

            queue.asyncAfter(deadline: .now() + 0.1) {
                guard !responded else { return }
                responded = true
                connection.cancel()
                continuation.resume(returning: false)
            }
        }
    }

    func stopEngine() {
        shouldRun = false
        process?.terminate()
        process = nil
        status = "detenido"
    }

    @MainActor
    func sync(streams: [ActiveChannelStream]) async {
        guard await ensureReady() else {
            status = "API go2rtc no disponible"
            return
        }

        let streamsURL = base.appendingPathComponent("api/streams")
        let expected = Set(streams.map(\.streamName))
        if let (data, _) = try? await URLSession.shared.data(from: streamsURL),
           let existing = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            for name in existing.keys where !expected.contains(name) {
                if (try? await deleteStream(name: name)) == nil {
                    log.add(.warning, "no se pudo quitar el stream huérfano \(name)")
                }
            }
        }
        for st in streams {
            if (try? await putStream(name: st.streamName, src: st.url)) == nil {
                log.add(.error, "fallo al sincronizar \(st.displayName)")
            }
        }
        status = "\(streams.count) canales sincronizados"
        log.add(.info, "\(streams.count) canales sincronizados en go2rtc")
    }

    func probe(url: String) async -> Bool {
        var comps = URLComponents(url: base.appendingPathComponent("api/streams"), resolvingAgainstBaseURL: false)!
        comps.queryItems = [URLQueryItem(name: "src", value: url)]
        var request = URLRequest(url: comps.url!)
        request.timeoutInterval = 4
        do {
            let (data, response) = try await URLSession.shared.data(for: request)
            guard (response as? HTTPURLResponse)?.statusCode == 200 else { return false }
            if let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let producers = json["producers"] as? [[String: Any]], !producers.isEmpty {
                return true
            }
            return false
        } catch {
            return false
        }
    }

    func putStream(name: String, src: String) async throws {
        var comps = URLComponents(url: base.appendingPathComponent("api/streams"), resolvingAgainstBaseURL: false)!
        comps.queryItems = [
            URLQueryItem(name: "name", value: name),
            URLQueryItem(name: "src", value: src),
        ]
        var request = URLRequest(url: comps.url!)
        request.httpMethod = "PUT"
        _ = try await URLSession.shared.data(for: request)
    }

    func deleteStream(name: String) async throws {
        var comps = URLComponents(url: base.appendingPathComponent("api/streams"), resolvingAgainstBaseURL: false)!
        comps.queryItems = [
            URLQueryItem(name: "src", value: name),
            URLQueryItem(name: "name", value: name)
        ]
        var request = URLRequest(url: comps.url!)
        request.httpMethod = "DELETE"
        _ = try await URLSession.shared.data(for: request)
    }
}
