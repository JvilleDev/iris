import SwiftUI

struct MainVMSView: View {
    @ObservedObject var store: CameraStore
    @EnvironmentObject private var engine: Go2RTCManager
    @State private var fullscreenStream: ActiveChannelStream?

    var body: some View {
        ZStack {
            Color(nsColor: .windowBackgroundColor).ignoresSafeArea()
            if !engine.isReady {
                ProgressView("Arrancando motor de video…")
                    .padding(.top, 140)
            } else if store.hosts.isEmpty {
                ContentUnavailableView(
                    "Sin canales de video",
                    systemImage: "video.slash",
                    description: Text("Añade un Host con canales en la pestaña Dispositivos")
                )
                .padding(.top, 140)
            } else {
                HSplitView {
                    CameraSidebarView(store: store, onSync: sync)
                        .frame(minWidth: 250, idealWidth: 290, maxWidth: 340)
                    if let targetStream = fullscreenStream {
                        FullscreenChannelView(store: store, stream: targetStream, onClose: {
                            fullscreenStream = nil
                        })
                        .transition(.asymmetric(insertion: .scale(scale: 0.95).combined(with: .opacity), removal: .opacity))
                    } else {
                        CameraGridPane(store: store, fullscreenStream: $fullscreenStream, onSync: sync)
                    }
                }
            }
        }
    }

    private func sync() {
        Task { await engine.sync(streams: store.gridStreams) }
    }
}

// Drag & drop payload: solo el channelId (UUID) viaja en el arrastre
private struct ChannelDrag: Codable, Transferable {
    let channelId: UUID

    static var transferRepresentation: some TransferRepresentation {
        CodableRepresentation(contentType: .data)
    }
}

private struct CameraSidebarView: View {
    @ObservedObject var store: CameraStore
    var onSync: () -> Void

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 6) {
                Text("Canales disponibles")
                    .font(.headline)
                    .padding(.horizontal, 6)
                    .padding(.bottom, 2)
                ForEach(store.hosts) { host in
                    if !host.channels.isEmpty {
                        HostSection(store: store, host: host, onSync: onSync)
                    }
                }
            }
            .padding(10)
        }
        .background(.regularMaterial)
    }
}

private struct HostSection: View {
    @ObservedObject var store: CameraStore
    let host: HostDevice
    var onSync: () -> Void
    @State private var isExpanded = true

    var body: some View {
        DisclosureGroup(isExpanded: $isExpanded) {
            VStack(spacing: 4) {
                ForEach(host.channels) { ch in
                    HStack(spacing: 8) {
                        Image(systemName: "video.fill")
                            .font(.caption)
                            .foregroundStyle(.blue.opacity(0.8))
                        Text(ch.name)
                            .font(.callout)
                            .fontWeight(.medium)
                            .lineLimit(1)
                        Spacer()
                        Text("Ch \(ch.channelNumber)")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 5)
                    .background(.white.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                    .draggable(ChannelDrag(channelId: ch.id))
                    .help("Arrastrar al grid para mostrar")
                }
            }
            .padding(.leading, 4)
        } label: {
            HStack(spacing: 8) {
                Image(systemName: host.channels.count > 1 ? "server.rack" : "camera.fill")
                    .foregroundStyle(.blue)
                Text(host.name)
                    .fontWeight(.semibold)
                    .lineLimit(1)
                Text(host.host)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                Spacer()
                Button {
                    toggleQuality()
                } label: {
                    Image(systemName: host.channels.first?.stream == .sub ? "bolt.fill" : "sparkles")
                }
                .buttonStyle(.borderless)
                .controlSize(.small)
                .help(host.channels.first?.stream == .sub ? "Cambiar a Alta Resolución (HD)" : "Cambiar a Baja Resolución")
            }
        }
    }

    private func toggleQuality() {
        var updated = host
        let target: CameraStream = (host.channels.first?.stream == .sub) ? .main : .sub
        updated.channels = host.channels.map { ch in
            var c = ch
            c.stream = target
            return c
        }
        store.updateHost(updated)
        onSync()
    }
}

private struct CameraGridPane: View {
    @ObservedObject var store: CameraStore
    @Binding var fullscreenStream: ActiveChannelStream?
    var onSync: () -> Void

    private var columns: [GridItem] {
        Array(repeating: GridItem(.flexible(), spacing: 10), count: store.gridLayout.size)
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Rejilla de visualización")
                    .font(.headline)
                Spacer()
                Picker("Tamaño", selection: Binding(
                    get: { store.gridLayout.size },
                    set: { store.setGridSize($0); onSync() }
                )) {
                    ForEach([2, 3, 4], id: \.self) { n in
                        Text("\(n) × \(n)").tag(n)
                    }
                }
                .pickerStyle(.segmented)
                .frame(width: 200)
                .labelsHidden()
            }
            .padding(12)

            if store.gridStreams.isEmpty {
                Text("Arrastra cámaras desde la barra lateral al grid")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity)
                    .padding(.bottom, 4)
            }

            ScrollView {
                LazyVGrid(columns: columns, spacing: 10) {
                    ForEach(Array(store.gridLayout.slots.enumerated()), id: \.offset) { index, channelId in
                        CameraGridCell(
                            store: store,
                            index: index,
                            channelId: channelId,
                            onSync: onSync,
                            onFullscreen: { fullscreenStream = $0 }
                        )
                    }
                }
                .padding(16)
            }
        }
    }
}

private struct CameraGridCell: View {
    @ObservedObject var store: CameraStore
    let index: Int
    let channelId: UUID?
    var onSync: () -> Void
    var onFullscreen: (ActiveChannelStream) -> Void

    var body: some View {
        Group {
            if let channelId, let stream = store.allActiveStreams.first(where: { $0.id == channelId }) {
                ChannelTile(stream: stream)
                    .draggable(ChannelDrag(channelId: channelId))
                    .onTapGesture(count: 2) { onFullscreen(stream) }
                    .help("Doble clic para expandir · arrastrar para reordenar")
            } else {
                ZStack {
                    RoundedRectangle(cornerRadius: 12)
                        .fill(.white.opacity(0.02))
                    RoundedRectangle(cornerRadius: 12)
                        .strokeBorder(.white.opacity(0.15), style: StrokeStyle(lineWidth: 1.5, dash: [6]))
                    VStack(spacing: 6) {
                        Image(systemName: "video.badge.plus")
                        Text("Arrastrar cámara aquí")
                    }
                    .font(.caption)
                    .foregroundStyle(.secondary)
                }
            }
        }
        .aspectRatio(16.0 / 9.0, contentMode: .fit)
        .contentShape(Rectangle())
        .dropDestination(for: ChannelDrag.self) { items, _ in
            guard let drag = items.first else { return false }
            store.place(drag.channelId, at: index)
            onSync()
            return true
        }
    }
}

private struct FullscreenChannelView: View {
    @ObservedObject var store: CameraStore
    let stream: ActiveChannelStream
    var onClose: () -> Void
    @EnvironmentObject private var engine: Go2RTCManager

    @StateObject private var vision = VisionDetector()
    @State private var hdStreamName: String?
    @State private var currentScale: CGFloat = 1.0
    @State private var lastScale: CGFloat = 1.0
    @State private var offset: CGSize = .zero
    @State private var lastOffset: CGSize = .zero

    var body: some View {
        ZStack(alignment: .topTrailing) {
            Color.black.ignoresSafeArea()

            ZStack {
                if let hdStreamName {
                    GeometryReader { geo in
                        let videoRect = Self.aspectFitRect(frameSize: vision.frameSize, in: geo.size)
                        ZStack(alignment: .bottomLeading) {
                            ZStack {
                                CameraStreamView(streamName: hdStreamName, onStatusChange: nil, objectFit: "contain")
                                    .frame(width: videoRect.width, height: videoRect.height)

                                // Superposición de Cuadros de IA (personas): coordenadas relativas a la caja de video,
                                // así el zoom/pan mueve video y cajas como una sola unidad.
                                ForEach(vision.detectedObjects) { obj in
                                    ZStack(alignment: .topLeading) {
                                        RoundedRectangle(cornerRadius: 6)
                                            .strokeBorder(obj.colorValue, lineWidth: 2.5)
                                            .background(obj.colorValue.opacity(0.15), in: RoundedRectangle(cornerRadius: 6))

                                        Text("\(obj.label) (\(Int(obj.confidence * 100))%)")
                                            .font(.caption2)
                                            .fontWeight(.bold)
                                            .foregroundStyle(.white)
                                            .padding(.horizontal, 6)
                                            .padding(.vertical, 2)
                                            .background(obj.colorValue, in: RoundedRectangle(cornerRadius: 4))
                                            .offset(y: -18)
                                    }
                                    .frame(width: obj.width * videoRect.width, height: obj.height * videoRect.height)
                                    .position(x: obj.x * videoRect.width, y: obj.y * videoRect.height)
                                }
                            }
                            .frame(width: videoRect.width, height: videoRect.height)
                            .position(x: geo.size.width / 2, y: geo.size.height / 2)
                            .scaleEffect(currentScale)
                            .offset(offset)
                            .overlay(
                                ScrollWheelZoomView(
                                    onZoom: { deltaScale in
                                        let newScale = min(max(currentScale + deltaScale, 1.0), 6.0)
                                        withAnimation(.interactiveSpring()) {
                                            currentScale = newScale
                                            offset = Self.clampedOffset(offset, scale: newScale, videoSize: videoRect.size, container: geo.size)
                                            if newScale <= 1.0 {
                                                offset = .zero
                                                lastOffset = .zero
                                            } else {
                                                lastOffset = offset
                                            }
                                        }
                                    },
                                    onPan: { panDelta in
                                        guard currentScale > 1.0 else { return }
                                        let proposed = CGSize(
                                            width: offset.width + panDelta.width,
                                            height: offset.height + panDelta.height
                                        )
                                        offset = Self.clampedOffset(proposed, scale: currentScale, videoSize: videoRect.size, container: geo.size)
                                        lastOffset = offset
                                    },
                                    onDoubleTap: {
                                        withAnimation(.spring()) {
                                            if currentScale > 1.0 {
                                                currentScale = 1.0
                                                offset = .zero
                                                lastOffset = .zero
                                            } else {
                                                currentScale = 2.5
                                            }
                                        }
                                    }
                                )
                            )

                            // PiP: minimapa en la esquina inferior izquierda
                            if currentScale > 1.0 {
                                ZoomMinimapView(
                                    streamName: hdStreamName,
                                    scale: currentScale,
                                    offset: offset,
                                    videoRect: videoRect,
                                    containerSize: geo.size
                                )
                                .padding(20)
                                .transition(.opacity.combined(with: .scale(scale: 0.95)))
                            }
                        }
                        .frame(width: geo.size.width, height: geo.size.height)
                        .clipped()
                    }
                    .transition(.opacity.animation(.easeInOut(duration: 0.5)))
                } else {
                    VStack(spacing: 12) {
                        ProgressView()
                            .tint(.white)
                        Text("Abriendo flujo de Alta Definición (HD)…")
                            .font(.subheadline)
                            .foregroundStyle(.white.opacity(0.8))
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .ignoresSafeArea()

            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 8) {
                        Text(stream.channelName)
                            .font(.title2)
                            .fontWeight(.bold)
                            .foregroundStyle(.white)

                        Text("HD 4K")
                            .font(.caption2)
                            .fontWeight(.semibold)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(.green.opacity(0.8), in: Capsule())

                        if currentScale > 1.0 {
                            Text(String(format: "Zoom: %.1fx", currentScale))
                                .font(.caption2)
                                .fontWeight(.bold)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(.blue.opacity(0.8), in: Capsule())
                                .foregroundStyle(.white)
                        }
                    }
                    Text("\(stream.hostName) — \(stream.host)")
                        .font(.subheadline)
                        .foregroundStyle(.white.opacity(0.7))
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .background(.black.opacity(0.75), in: RoundedRectangle(cornerRadius: 12))

                Spacer()

                HStack(spacing: 12) {
                    if currentScale > 1.0 {
                        Button {
                            withAnimation(.spring()) {
                                currentScale = 1.0
                                offset = .zero
                                lastOffset = .zero
                            }
                        } label: {
                            Label("Restablecer Zoom", systemImage: "arrow.counterclockwise")
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                    }

                    Button {
                        onClose()
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 28, weight: .semibold))
                            .foregroundStyle(.white.opacity(0.85))
                    }
                    .buttonStyle(.plain)
                    .keyboardShortcut(.escape, modifiers: [])
                    .help("Cerrar (Esc)")
                }
            }
            .padding(20)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color.black)
        .onDisappear {
            vision.stop()
            Task {
                if let hdName = hdStreamName {
                    try? await engine.deleteStream(name: hdName)
                }
                await engine.sync(streams: store.gridStreams)
            }
        }
        .task {
            await pauseOtherStreams()
            if let hostDevice = store.hosts.first(where: { $0.id == stream.hostId }) {
                let hdName = "\(stream.streamName)_hd"
                let hdURL = HostDevice.buildURL(
                    brand: hostDevice.brand,
                    host: hostDevice.host,
                    port: hostDevice.port,
                    username: hostDevice.username,
                    password: hostDevice.password,
                    channel: stream.channelNumber,
                    stream: .main,
                    path: ""
                )
                _ = try? await engine.putStream(name: hdName, src: hdURL)
                withAnimation(.easeInOut(duration: 0.4)) {
                    self.hdStreamName = hdName
                    self.vision.start(rtspURL: hdURL)
                }
            }
        }
    }

    // Pausa en go2rtc los demás canales para liberar CPU/ancho de banda mientras se ve uno en pantalla completa.
    private func pauseOtherStreams() async {
        for other in store.gridStreams where other.id != stream.id {
            try? await engine.deleteStream(name: other.streamName)
        }
    }

    private static func aspectFitRect(frameSize: CGSize?, in container: CGSize) -> CGRect {
        guard let frameSize, frameSize.width > 0, frameSize.height > 0 else {
            return CGRect(origin: .zero, size: container)
        }
        let scale = min(container.width / frameSize.width, container.height / frameSize.height)
        let size = CGSize(width: frameSize.width * scale, height: frameSize.height * scale)
        return CGRect(
            x: (container.width - size.width) / 2,
            y: (container.height - size.height) / 2,
            width: size.width,
            height: size.height
        )
    }

    // ponytail: clampedOffset limits pan so the scaled video never leaves container screen bounds
    private static func clampedOffset(_ proposed: CGSize, scale: CGFloat, videoSize: CGSize, container: CGSize) -> CGSize {
        guard scale > 1.0 else { return .zero }
        let scaledW = videoSize.width * scale
        let scaledH = videoSize.height * scale
        let maxX = max(0, (scaledW - container.width) / 2)
        let maxY = max(0, (scaledH - container.height) / 2)
        return CGSize(
            width: min(max(proposed.width, -maxX), maxX),
            height: min(max(proposed.height, -maxY), maxY)
        )
    }
}

// Minimapa PiP: muestra la imagen completa y un marco con la zona visible del zoom.
private struct ZoomMinimapView: View {
    let streamName: String
    let scale: CGFloat
    let offset: CGSize
    let videoRect: CGRect
    let containerSize: CGSize

    private let mapWidth: CGFloat = 180
    private var mapHeight: CGFloat { mapWidth * (videoRect.height > 0 ? videoRect.height / videoRect.width : 9.0/16.0) }

    private var viewportRect: CGRect {
        let scaledW = videoRect.width * scale
        let scaledH = videoRect.height * scale
        let visibleWFrac = min(1.0, containerSize.width / max(1, scaledW))
        let visibleHFrac = min(1.0, containerSize.height / max(1, scaledH))

        let boxW = mapWidth * visibleWFrac
        let boxH = mapHeight * visibleHFrac

        let normCenterX = 0.5 - (offset.width / max(1, scaledW))
        let normCenterY = 0.5 - (offset.height / max(1, scaledH))

        let boxCenterX = mapWidth * normCenterX
        let boxCenterY = mapHeight * normCenterY

        return CGRect(
            x: min(max(0, boxCenterX - boxW / 2), mapWidth - boxW),
            y: min(max(0, boxCenterY - boxH / 2), mapHeight - boxH),
            width: boxW,
            height: boxH
        )
    }

    var body: some View {
        ZStack(alignment: .topLeading) {
            CameraStreamView(streamName: streamName, onStatusChange: nil, objectFit: "contain")
                .frame(width: mapWidth, height: mapHeight)
                .background(Color.black)

            RoundedRectangle(cornerRadius: 3)
                .strokeBorder(Color.white, lineWidth: 1.5)
                .background(Color.white.opacity(0.15))
                .frame(width: viewportRect.width, height: viewportRect.height)
                .offset(x: viewportRect.minX, y: viewportRect.minY)
        }
        .frame(width: mapWidth, height: mapHeight)
        .clipShape(RoundedRectangle(cornerRadius: 6))
        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(.white.opacity(0.4), lineWidth: 1))
        .shadow(color: .black.opacity(0.6), radius: 8, x: 0, y: 4)
    }
}

private struct ChannelTile: View {
    let stream: ActiveChannelStream
    @State private var status: StreamTileStatus = .connecting
    @State private var errorMessage: String?
    @State private var isOpacityVisible = false

    var body: some View {
        ZStack {
            CameraStreamView(streamName: stream.streamName, onStatusChange: { newStatus in
                withAnimation(.easeInOut(duration: 0.4)) {
                    status = newStatus
                    if case .playing = newStatus {
                        isOpacityVisible = true
                    }
                }
                if case .failed(let msg) = newStatus {
                    errorMessage = msg
                }
            })
            .aspectRatio(16.0 / 9.0, contentMode: .fit)
            .allowsHitTesting(false)
            .opacity(isOpacityVisible ? 1.0 : 0.0)
            .animation(.easeInOut(duration: 0.5), value: isOpacityVisible)
            .background(Color.black)

            // Overlays según el estado del Stream
            switch status {
            case .connecting:
                VStack(spacing: 8) {
                    ProgressView()
                        .controlSize(.small)
                        .tint(.white)
                    Text("Conectando flujo RTSP…")
                        .font(.caption2)
                        .foregroundStyle(.white.opacity(0.8))
                }
                .padding(12)
                .background(.black.opacity(0.65), in: RoundedRectangle(cornerRadius: 8))

            case .failed(let err):
                VStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.title2)
                        .foregroundStyle(.orange)
                    Text("Error de Conexión")
                        .font(.caption)
                        .fontWeight(.bold)
                        .foregroundStyle(.white)
                    Text(err.contains("401") || err.contains("Unauthorized") ? "Credenciales Incorrectas (401)" : "Sin respuesta RTSP / IP inalcanzable")
                        .font(.caption2)
                        .multilineTextAlignment(.center)
                        .foregroundStyle(.white.opacity(0.85))
                        .padding(.horizontal, 8)
                }
                .padding(10)
                .background(.black.opacity(0.85), in: RoundedRectangle(cornerRadius: 8))

            case .playing:
                EmptyView()
            }
        }
        .aspectRatio(16.0 / 9.0, contentMode: .fit)
        .overlay(alignment: .topLeading) {
            HStack(spacing: 6) {
                Circle()
                    .fill(statusColor)
                    .frame(width: 8, height: 8)
                Text(stream.channelName)
                    .font(.caption)
                    .fontWeight(.semibold)
                    .foregroundStyle(.white)
                    .lineLimit(1)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(.black.opacity(0.7), in: Capsule())
            .padding(8)
        }
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(.white.opacity(0.12)))
        .shadow(color: .black.opacity(0.3), radius: 6, x: 0, y: 3)
    }

    private var statusColor: Color {
        switch status {
        case .connecting: return .yellow
        case .playing: return .green
        case .failed: return .red
        }
    }
}

private struct ScrollWheelZoomView: NSViewRepresentable {
    let onZoom: (CGFloat) -> Void
    let onPan: (CGSize) -> Void
    let onDoubleTap: () -> Void

    func makeNSView(context: Context) -> ScrollListenerNSView {
        let view = ScrollListenerNSView()
        view.onZoom = onZoom
        view.onPan = onPan
        view.onDoubleTap = onDoubleTap
        return view
    }

    func updateNSView(_ nsView: ScrollListenerNSView, context: Context) {
        nsView.onZoom = onZoom
        nsView.onPan = onPan
        nsView.onDoubleTap = onDoubleTap
    }

    class ScrollListenerNSView: NSView {
        var onZoom: ((CGFloat) -> Void)?
        var onPan: ((CGSize) -> Void)?
        var onDoubleTap: (() -> Void)?

        override var acceptsFirstResponder: Bool { true }

        override func hitTest(_ aPoint: NSPoint) -> NSView? {
            return self
        }

        override func scrollWheel(with event: NSEvent) {
            let isCmdOrOpt = event.modifierFlags.contains(.command) || event.modifierFlags.contains(.option)
            if isCmdOrOpt {
                let delta = event.hasPreciseScrollingDeltas ? event.scrollingDeltaY * 0.01 : event.deltaY * 0.04
                onZoom?(delta)
            } else {
                if event.hasPreciseScrollingDeltas {
                    onPan?(CGSize(width: event.scrollingDeltaX, height: event.scrollingDeltaY))
                } else {
                    onPan?(CGSize(width: event.deltaX * 10.0, height: event.deltaY * 10.0))
                }
            }
        }

        override func mouseDragged(with event: NSEvent) {
            onPan?(CGSize(width: event.deltaX, height: event.deltaY))
        }

        override func magnify(with event: NSEvent) {
            onZoom?(event.magnification * 2.0)
        }

        override func mouseDown(with event: NSEvent) {
            if event.clickCount == 2 {
                onDoubleTap?()
            }
        }
    }
}
