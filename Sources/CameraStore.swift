import Foundation

enum CameraBrand: String, Codable, CaseIterable, Identifiable {
    case dahua, hikvision, reolink, onvif, generic

    var id: String { rawValue }

    var label: String {
        switch self {
        case .dahua: return "Dahua (RTSP)"
        case .hikvision: return "Hikvision (RTSP)"
        case .reolink: return "Reolink (RTSP)"
        case .onvif: return "ONVIF (genérico)"
        case .generic: return "RTSP genérico"
        }
    }

    var supportsChannelScan: Bool { self == .dahua || self == .hikvision || self == .reolink }

    var defaultPort: String {
        self == .onvif ? "8000" : "554"
    }
}

enum CameraStream: String, Codable, CaseIterable, Identifiable {
    case main, sub

    var id: String { rawValue }
    var label: String { self == .main ? "Principal (HD)" : "Sub (Baja Res)" }
    var subtypeValue: String { self == .main ? "0" : "1" }
}

struct DeviceChannel: Identifiable, Codable, Equatable {
    let id: UUID
    var name: String
    var channelNumber: Int
    var stream: CameraStream
    var path: String

    init(id: UUID = UUID(), name: String, channelNumber: Int = 1, stream: CameraStream = .sub, path: String = "") {
        self.id = id
        self.name = name
        self.channelNumber = channelNumber
        self.stream = stream
        self.path = path
    }
}

struct HostDevice: Identifiable, Codable, Equatable {
    let id: UUID
    var name: String
    var brand: CameraBrand
    var host: String
    var port: String
    var username: String
    var password: String
    var channels: [DeviceChannel]

    init(id: UUID = UUID(), name: String, brand: CameraBrand = .generic,
         host: String = "", port: String = "554", username: String = "",
         password: String = "", channels: [DeviceChannel] = []) {
        self.id = id
        self.name = name
        self.brand = brand
        self.host = host
        self.port = port
        self.username = username
        self.password = password
        self.channels = channels
    }

    func url(for channel: DeviceChannel) -> String {
        Self.buildURL(brand: brand, host: host, port: port, username: username,
                      password: password, channel: channel.channelNumber, stream: channel.stream, path: channel.path)
    }

    static func buildURL(brand: CameraBrand, host: String, port: String,
                         username: String, password: String, channel: Int,
                         stream: CameraStream, path: String) -> String {
        let creds = credentials(username: username, password: password)
        let hostPort = port.isEmpty ? host : "\(host):\(port)"
        switch brand {
        case .dahua:
            return "rtsp://\(creds)\(hostPort)/cam/realmonitor?channel=\(channel)&subtype=\(stream.subtypeValue)&unicast=true&proto=Onvif"
        case .hikvision:
            let sub = stream == .main ? "1" : "2"
            return "rtsp://\(creds)\(hostPort)/Streaming/Channels/10\(channel)\(sub)"
        case .reolink:
            let kind = stream == .main ? "main" : "sub"
            return "rtsp://\(creds)\(hostPort)/h264Preview_0\(channel)_\(kind)"
        case .onvif:
            let profile = stream == .main ? "MediaProfile00000" : "MediaProfile00001"
            return "onvif://\(creds)\(hostPort)?subtype=\(profile)"
        case .generic:
            let p = path.hasPrefix("/") ? path : "/\(path.isEmpty ? "live" : path)"
            return "rtsp://\(creds)\(hostPort)\(p)"
        }
    }

    private static func credentials(username: String, password: String) -> String {
        guard !username.isEmpty else { return "" }
        let u = username.addingPercentEncoding(withAllowedCharacters: .urlUserAllowed) ?? username
        let p = password.addingPercentEncoding(withAllowedCharacters: .urlPasswordAllowed) ?? password
        return "\(u):\(p)@"
    }
}

// Representa un canal plano a sincronizar en go2rtc / renderizar en grid
struct ActiveChannelStream: Identifiable {
    let id: UUID
    let hostName: String
    let channelName: String
    let host: String
    let channelNumber: Int
    let url: String
    let hostId: UUID

    var streamName: String { id.uuidString }
    var displayName: String { "\(hostName) – \(channelName)" }
}

// Rejilla de visualización: slots por índice (posición en el grid NxN) → channelId
struct GridLayout: Codable, Equatable {
    var size: Int
    var slots: [UUID?]

    static func empty(_ size: Int) -> GridLayout {
        GridLayout(size: size, slots: Array(repeating: nil, count: size * size))
    }
}

final class CameraStore: ObservableObject {
    @Published var hosts: [HostDevice] = []
    @Published var gridLayout = GridLayout.empty(3)
    weak var log: EventLog?

    private static var fileURL: URL {
        let dir = FileManager.default
            .urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Iris", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir.appendingPathComponent("hosts.json")
    }

    private static var legacyFileURL: URL {
        let dir = FileManager.default
            .urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Iris", isDirectory: true)
        return dir.appendingPathComponent("cameras.json")
    }

    private static var layoutURL: URL {
        Self.fileURL.deletingLastPathComponent().appendingPathComponent("layout.json")
    }

    init() {
        load()
        loadLayout()
    }

    var allActiveStreams: [ActiveChannelStream] {
        var streams: [ActiveChannelStream] = []
        for host in hosts {
            for ch in host.channels {
                streams.append(ActiveChannelStream(
                    id: ch.id,
                    hostName: host.name,
                    channelName: ch.name,
                    host: host.host,
                    channelNumber: ch.channelNumber,
                    url: host.url(for: ch),
                    hostId: host.id
                ))
            }
        }
        return streams
    }

    // Solo los canales colocados en el grid se sincronizan/cargan en go2rtc
    var gridStreams: [ActiveChannelStream] {
        allActiveStreams.filter { gridLayout.slots.contains($0.id) }
    }

    func setGridSize(_ n: Int) {
        guard n >= 2, n != gridLayout.size else { return }
        let count = n * n
        var slots = gridLayout.slots
        if slots.count > count {
            slots = Array(slots.prefix(count))
        } else {
            slots += Array(repeating: nil, count: count - slots.count)
        }
        gridLayout = GridLayout(size: n, slots: slots)
        saveLayout()
    }

    func place(_ channelId: UUID, at index: Int) {
        guard index >= 0, index < gridLayout.slots.count else { return }
        if let current = gridLayout.slots.firstIndex(of: channelId) {
            gridLayout.slots.swapAt(current, index)
        } else {
            gridLayout.slots[index] = channelId
        }
        saveLayout()
    }

    func removeFromGrid(_ channelId: UUID) {
        guard gridLayout.slots.contains(channelId) else { return }
        gridLayout.slots = gridLayout.slots.map { $0 == channelId ? nil : $0 }
        saveLayout()
    }

    func addHost(_ host: HostDevice) {
        hosts.append(host)
        save()
    }

    func updateHost(_ host: HostDevice) {
        guard let i = hosts.firstIndex(where: { $0.id == host.id }) else { return }
        hosts[i] = host
        save()
    }

    func removeHost(_ host: HostDevice) {
        for ch in host.channels { removeFromGrid(ch.id) }
        hosts.removeAll { $0.id == host.id }
        save()
    }

    func removeChannel(from hostId: UUID, channelId: UUID) {
        removeFromGrid(channelId)
        guard let i = hosts.firstIndex(where: { $0.id == hostId }) else { return }
        hosts[i].channels.removeAll { $0.id == channelId }
        if hosts[i].channels.isEmpty {
            hosts.remove(at: i)
        }
        save()
    }

    func updateCredentials(hostId: UUID, username: String, password: String) {
        if let i = hosts.firstIndex(where: { $0.id == hostId }) {
            hosts[i].username = username
            hosts[i].password = password
            save()
        }
    }

    @MainActor
    func discoverChannelsForHost(hostId: UUID, engine: Go2RTCManager) async {
        guard let host = hosts.first(where: { $0.id == hostId }) else { return }

        log?.add(.info, "Iniciando autodescubrimiento de canales para \(host.name) (\(host.host))…")

        var discovered: [DeviceChannel] = []

        // 1. Obtener títulos de canales si es Dahua via CGI
        if host.brand == .dahua {
            if let dahuaTitles = await fetchDahuaChannelTitles(host: host), !dahuaTitles.isEmpty {
                discovered = dahuaTitles
            }
        }

        // 2. Si no es Dahua o falló CGI, probar ONVIF / sondas rápidas
        if discovered.isEmpty {
            await withTaskGroup(of: (Int, Bool).self) { group in
                let maxChannels = host.brand.supportsChannelScan ? 16 : 1
                for c in 1...maxChannels {
                    let testURL = HostDevice.buildURL(
                        brand: host.brand,
                        host: host.host,
                        port: host.port,
                        username: host.username,
                        password: host.password,
                        channel: c,
                        stream: .sub,
                        path: ""
                    )
                    group.addTask {
                        let ok = await engine.probe(url: testURL)
                        return (c, ok)
                    }
                }

                for await (c, ok) in group {
                    if ok {
                        discovered.append(DeviceChannel(name: "Canal \(c)", channelNumber: c, stream: .sub))
                    }
                }
            }
        }

        discovered.sort { $0.channelNumber < $1.channelNumber }

        if let i = hosts.firstIndex(where: { $0.id == hostId }) {
            if discovered.isEmpty {
                // Fallback por defecto si no hubo respuesta
                if hosts[i].channels.isEmpty {
                    hosts[i].channels = (1...16).map { DeviceChannel(name: "Canal \($0)", channelNumber: $0, stream: .sub) }
                }
                log?.add(.warning, "No se obtuvieron nombres en \(host.name). Creados 16 canales por defecto.")
            } else {
                hosts[i].channels = discovered
                log?.add(.info, "Se autodescubrieron \(discovered.count) canales con nombres reales en \(host.name).")
            }
            save()
        }
    }

    private func fetchDahuaChannelTitles(host: HostDevice) async -> [DeviceChannel]? {
        let creds = host.username.isEmpty ? "" : "\(host.username):\(host.password)"
        let hostPort = host.port.isEmpty ? host.host : "\(host.host):\(host.port)"
        guard let url = URL(string: "http://\(host.host)/cgi-bin/configManager.cgi?action=getConfig&name=ChannelTitle") else { return nil }

        let session = URLSession(configuration: .ephemeral)
        var req = URLRequest(url: url)
        req.timeoutInterval = 4

        // Si tenemos credenciales, aplicamos autenticación básica o digest
        if !host.username.isEmpty {
            let loginData = "\(host.username):\(host.password)".data(using: .utf8)?.base64EncodedString() ?? ""
            req.setValue("Basic \(loginData)", forHTTPHeaderField: "Authorization")
        }

        guard let (data, response) = try? await session.data(for: req),
              (response as? HTTPURLResponse)?.statusCode == 200,
              let text = String(data: data, encoding: .utf8) else {
            return nil
        }

        var channels: [DeviceChannel] = []
        let lines = text.components(separatedBy: .newlines)
        for line in lines {
            // Ejemplo: table.ChannelTitle[0].Name=pared beltran
            if line.contains("table.ChannelTitle[") && line.contains("].Name=") {
                let parts = line.components(separatedBy: "].Name=")
                if parts.count == 2 {
                    let indexStr = parts[0].replacingOccurrences(of: "table.ChannelTitle[", with: "")
                    if let idx = Int(indexStr) {
                        let name = parts[1].trimmingCharacters(in: .whitespaces)
                        if !name.isEmpty {
                            channels.append(DeviceChannel(name: name, channelNumber: idx + 1, stream: .sub))
                        }
                    }
                }
            }
        }
        return channels.isEmpty ? nil : channels
    }

    private func save() {
        do {
            try JSONEncoder().encode(hosts).write(to: Self.fileURL, options: .atomic)
        } catch {
            log?.add(.error, "No se pudo guardar la configuración de hosts: \(error.localizedDescription)")
        }
    }

    private func saveLayout() {
        try? JSONEncoder().encode(gridLayout).write(to: Self.layoutURL, options: .atomic)
    }

    private func loadLayout() {
        if let data = try? Data(contentsOf: Self.layoutURL),
           let decoded = try? JSONDecoder().decode(GridLayout.self, from: data) {
            gridLayout = decoded
        }
    }

    private func load() {
        if let data = try? Data(contentsOf: Self.fileURL),
           let decoded = try? JSONDecoder().decode([HostDevice].self, from: data) {
            hosts = decoded
            return
        }

        // Migración de formato antiguo cameras.json si existe
        if let data = try? Data(contentsOf: Self.legacyFileURL),
           let legacyCameras = try? JSONDecoder().decode([LegacyCamera].self, from: data) {
            var hostDict: [String: HostDevice] = [:]

            for cam in legacyCameras {
                let key = "\(cam.brand.rawValue)-\(cam.host)-\(cam.port)"
                let channel = DeviceChannel(id: cam.id, name: cam.name, channelNumber: cam.channel, stream: cam.stream, path: cam.path)
                if var existingHost = hostDict[key] {
                    existingHost.channels.append(channel)
                    hostDict[key] = existingHost
                } else {
                    let hostName = cam.host.isEmpty ? "Host" : cam.host
                    let newHost = HostDevice(
                        name: hostName,
                        brand: cam.brand,
                        host: cam.host,
                        port: cam.port,
                        username: cam.username,
                        password: cam.password,
                        channels: [channel]
                    )
                    hostDict[key] = newHost
                }
            }
            hosts = Array(hostDict.values)
            save()
        }
    }
}

private struct LegacyCamera: Codable {
    let id: UUID
    var name: String
    var brand: CameraBrand
    var host: String
    var port: String
    var username: String
    var password: String
    var channel: Int
    var stream: CameraStream
    var path: String
}
