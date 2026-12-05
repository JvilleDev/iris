import Foundation
import Network

enum DeviceCategory: String, Codable {
    case nvr = "NVR / Grabador"
    case camera = "Cámara IP"
    case unknown = "Dispositivo de Video"

    var iconName: String {
        switch self {
        case .nvr: return "server.rack"
        case .camera: return "camera.fill"
        case .unknown: return "video.fill"
        }
    }
}

struct DiscoveredDevice: Identifiable, Hashable {
    let id: String // IP address or UUID
    let ip: String
    let name: String
    let brand: CameraBrand
    let port: String
    let category: DeviceCategory
    let extraInfo: String

    func hash(into hasher: inout Hasher) {
        hasher.combine(ip)
        hasher.combine(port)
    }

    static func == (lhs: DiscoveredDevice, rhs: DiscoveredDevice) -> Bool {
        lhs.ip == rhs.ip && lhs.port == rhs.port
    }
}

final class NetworkDiscoveryManager: ObservableObject {
    @Published var isSearching = false
    @Published var discoveredDevices: [DiscoveredDevice] = []
    @Published var statusMessage = ""

    @MainActor
    func startDiscovery() async {
        isSearching = true
        discoveredDevices = []
        statusMessage = "Buscando dispositivos ONVIF y cámaras en la red local…"

        await withTaskGroup(of: Void.self) { group in
            // 1. Task para ONVIF WS-Discovery (UDP Multicast)
            group.addTask {
                await Self.discoverONVIFDevices { [weak self] device in
                    Task { @MainActor in
                        self?.addDiscoveredDevice(device)
                    }
                }
            }

            // 2. Task para escaneo de subred local
            group.addTask {
                await Self.scanLocalSubnet { [weak self] device in
                    Task { @MainActor in
                        self?.addDiscoveredDevice(device)
                    }
                }
            }
        }

        isSearching = false
        statusMessage = "Búsqueda finalizada. \(discoveredDevices.count) dispositivo(s) encontrado(s)."
    }

    @MainActor
    private func addDiscoveredDevice(_ device: DiscoveredDevice) {
        if !discoveredDevices.contains(device) {
            discoveredDevices.append(device)
            discoveredDevices.sort { lhs, rhs in
                Self.compareIPs(lhs.ip, rhs.ip)
            }
        }
    }

    private static func compareIPs(_ ip1: String, _ ip2: String) -> Bool {
        let parts1 = ip1.split(separator: ".").compactMap { Int($0) }
        let parts2 = ip2.split(separator: ".").compactMap { Int($0) }

        if parts1.count == 4 && parts2.count == 4 {
            for (p1, p2) in zip(parts1, parts2) {
                if p1 != p2 {
                    return p1 < p2
                }
            }
        }
        return ip1 < ip2
    }

    // MARK: - ONVIF WS-Discovery (UDP Multicast 239.255.255.250:3702)
    private static func discoverONVIFDevices(onFound: @escaping (DiscoveredDevice) -> Void) async {
        let probeMessage = """
        <?xml version="1.0" encoding="UTF-8"?>
        <e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope"
                    xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing"
                    xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery"
                    xmlns:dn="http://www.onvif.org/ver10/network/wsdl">
            <e:Header>
                <w:MessageID>uuid:\(UUID().uuidString)</w:MessageID>
                <w:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To>
                <w:Action>http://schemas.xmlsoap.org/ws/2005:04:discovery/Probe</w:Action>
            </e:Header>
            <e:Body>
                <d:Probe>
                    <d:Types>dn:NetworkVideoTransmitter</d:Types>
                </d:Probe>
            </e:Body>
        </e:Envelope>
        """

        guard let data = probeMessage.data(using: .utf8) else { return }

        let multicastHost = NWEndpoint.Host("239.255.255.250")
        let multicastPort = NWEndpoint.Port(integerLiteral: 3702)

        do {
            let connection = NWConnection(host: multicastHost, port: multicastPort, using: .udp)
            connection.start(queue: .global())

            try await Task.sleep(nanoseconds: 200_000_000)

            connection.send(content: data, completion: .contentProcessed({ _ in }))

            let endTime = Date().addingTimeInterval(2.5)
            while Date() < endTime {
                let (receivedData, _, isComplete, _) = await withCheckedContinuation { (continuation: CheckedContinuation<(Data?, NWConnection.ContentContext?, Bool, NWError?), Never>) in
                    connection.receive(minimumIncompleteLength: 1, maximumLength: 65535) { data, context, isComplete, error in
                        continuation.resume(returning: (data, context, isComplete, error))
                    }
                }

                if let receivedData, let responseString = String(data: receivedData, encoding: .utf8) {
                    if let parsed = parseONVIFProbeResponse(responseString) {
                        onFound(parsed)
                    }
                }

                if isComplete { break }
            }

            connection.cancel()
        } catch {}
    }

    private static func parseONVIFProbeResponse(_ xml: String) -> DiscoveredDevice? {
        guard let xaddrRange = xml.range(of: "<d:XAddrs>") ?? xml.range(of: "<XAddrs>") else { return nil }
        let afterXAddrs = xml[xaddrRange.upperBound...]
        guard let endXAddrs = afterXAddrs.range(of: "</") else { return nil }
        let xaddrUrlString = String(afterXAddrs[..<endXAddrs.lowerBound]).trimmingCharacters(in: .whitespacesAndNewlines)

        guard let url = URL(string: xaddrUrlString.components(separatedBy: " ").first ?? ""),
              let host = url.host else { return nil }

        let port = url.port != nil ? "\(url.port!)" : "80"

        var brand: CameraBrand = .onvif
        let lowerXML = xml.lowercased()
        if lowerXML.contains("dahua") {
            brand = .dahua
        } else if lowerXML.contains("hikvision") {
            brand = .hikvision
        } else if lowerXML.contains("reolink") {
            brand = .reolink
        }

        // Clasificación precisa ONVIF:
        // NetworkVideoRecorder (NVR) / Receiver / RecordingSearch es explícitamente un NVR/DVR.
        // Si sólo declara NetworkVideoTransmitter o Device, es una Cámara IP.
        var category: DeviceCategory = .camera
        if lowerXML.contains("networkvideorecorder") || lowerXML.contains("receiver") || lowerXML.contains("recorder") || lowerXML.contains("dvr") || lowerXML.contains("nvr") {
            category = .nvr
        } else {
            category = .camera
        }

        let devName = brand == .generic || brand == .onvif
            ? "\(category.rawValue) en \(host)"
            : "\(brand.label) (\(category.rawValue))"

        return DiscoveredDevice(
            id: "\(host):\(port)",
            ip: host,
            name: devName,
            brand: brand,
            port: port,
            category: category,
            extraInfo: "ONVIF WS-Discovery · \(category.rawValue)"
        )
    }

    // MARK: - Scan de subred local (Puertos RTSP / NVR comunes)
    private static func scanLocalSubnet(onFound: @escaping (DiscoveredDevice) -> Void) async {
        guard let localIP = getLocalIPAddress() else { return }
        let components = localIP.components(separatedBy: ".")
        guard components.count == 4 else { return }
        let prefix = "\(components[0]).\(components[1]).\(components[2])."

        let arpTable = getARPTable()

        await withTaskGroup(of: Void.self) { group in
            for i in 1...254 {
                let targetIP = "\(prefix)\(i)"
                if targetIP == localIP { continue }

                group.addTask {
                    if await checkPortOpen(ip: targetIP, port: 554, timeoutSeconds: 0.4) {
                        let mac = arpTable[targetIP] ?? ""
                        let (brand, vendorName) = resolveVendorFromMAC(mac)

                        // En escaneo directo por puerto 554 RTSP, la inmensa mayoría de endpoints son Cámaras IP.
                        // Solo marcamos como NVR si tiene abiertos explícitamente puertos exclusivos de gestión NVR (ej. 37777 Dahua NVR o 8000 SDK Hikvision NVR).
                        var isNVR = false
                        if brand == .dahua {
                            isNVR = await checkPortOpen(ip: targetIP, port: 37777, timeoutSeconds: 0.3)
                        } else if brand == .hikvision {
                            isNVR = await checkPortOpen(ip: targetIP, port: 8000, timeoutSeconds: 0.3)
                        }

                        let category: DeviceCategory = isNVR ? .nvr : .camera

                        let devName = vendorName.isEmpty
                            ? "\(category.rawValue) en \(targetIP)"
                            : "\(vendorName) (\(category.rawValue)) en \(targetIP)"

                        let extraInfo = mac.isEmpty
                            ? "Puerto RTSP 554 · \(category.rawValue)"
                            : "MAC: \(mac)\(vendorName.isEmpty ? "" : " (\(vendorName))") · \(category.rawValue)"

                        let dev = DiscoveredDevice(
                            id: "\(targetIP):554",
                            ip: targetIP,
                            name: devName,
                            brand: brand,
                            port: "554",
                            category: category,
                            extraInfo: extraInfo
                        )
                        onFound(dev)
                    }
                }
            }
        }
    }

    // MARK: - Lógica ARP y Fabricantes (OUI MAC Lookup)
    private static func getARPTable() -> [String: String] {
        var table: [String: String] = [:]
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/sbin/arp")
        process.arguments = ["-a"]
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice

        do {
            try process.run()
            process.waitUntilExit()
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            if let output = String(data: data, encoding: .utf8) {
                // Formato de salida de `arp -a`:
                // ? (192.168.1.50) at 3c:e3:6b:56:d0:90 on en0 ifscope [ethernet]
                let lines = output.components(separatedBy: "\n")
                for line in lines {
                    guard line.contains(" at ") else { continue }
                    let parts = line.components(separatedBy: " ")
                    if parts.count >= 4 {
                        let rawIP = parts[1].replacingOccurrences(of: "(", with: "").replacingOccurrences(of: ")", with: "")
                        let mac = parts[3]
                        if mac != "(incomplete)" && !mac.contains("permanent") {
                            table[rawIP] = mac.lowercased()
                        }
                    }
                }
            }
        } catch {}
        return table
    }

    private static func resolveVendorFromMAC(_ mac: String) -> (CameraBrand, String) {
        guard !mac.isEmpty else { return (.generic, "") }

        // Normalizar MAC (ej. 30:dd:aa:5c:c7:6f -> 30ddaa)
        let cleanMAC = mac.replacingOccurrences(of: ":", with: "")
                           .replacingOccurrences(of: "-", with: "")
                           .lowercased()
        guard cleanMAC.count >= 6 else { return (.generic, "") }

        let oui = String(cleanMAC.prefix(6))

        // OUIs conocidos de fabricantes de cámaras de seguridad
        switch oui {
        // Dahua Technology
        case "30ddaa", "bc325b", "4c11bf", "a41437", "d45383", "e42019", "f4e4ad", "001a15", "001212":
            return (.dahua, "Dahua")

        // Hikvision (Hangzhou Hikvision Digital Technology)
        case "3ce36b", "bcad28", "e02efe", "10521c", "4419b6", "803f5d", "ac220b", "b4a382", "c056e3":
            return (.hikvision, "Hikvision")

        // Reolink / Shenzhen Reolink Innovation
        case "ec71db", "102c6b", "9c8e99", "ec71d0":
            return (.reolink, "Reolink")

        // Hanwha / Samsung
        case "000918", "00166c", "0024e9", "700940":
            return (.generic, "Hanwha/Samsung")

        // Axis Communications
        case "00408c", "ac13df", "b8a44f", "0002d1":
            return (.generic, "Axis")

        // Uniview (UNV)
        case "6c2056", "38ad8a":
            return (.generic, "Uniview")

        default:
            return (.generic, "")
        }
    }

    private static func checkPortOpen(ip: String, port: UInt16, timeoutSeconds: Double) async -> Bool {
        let host = NWEndpoint.Host(ip)
        let nwPort = NWEndpoint.Port(integerLiteral: port)
        let connection = NWConnection(host: host, port: nwPort, using: .tcp)

        return await withCheckedContinuation { continuation in
            var hasResponded = false
            let queue = DispatchQueue(label: "port-scan-\(ip)")

            connection.stateUpdateHandler = { state in
                guard !hasResponded else { return }
                switch state {
                case .ready:
                    hasResponded = true
                    connection.cancel()
                    continuation.resume(returning: true)
                case .failed, .cancelled:
                    hasResponded = true
                    continuation.resume(returning: false)
                default:
                    break
                }
            }

            connection.start(queue: queue)

            queue.asyncAfter(deadline: .now() + timeoutSeconds) {
                guard !hasResponded else { return }
                hasResponded = true
                connection.cancel()
                continuation.resume(returning: false)
            }
        }
    }

    private static func getLocalIPAddress() -> String? {
        var address: String?
        var ifaddr: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&ifaddr) == 0, let firstAddr = ifaddr else { return nil }

        for ptr in sequence(first: firstAddr, next: { $0.pointee.ifa_next }) {
            let flags = Int32(ptr.pointee.ifa_flags)
            let addr = ptr.pointee.ifa_addr.pointee

            if (flags & (IFF_UP | IFF_RUNNING)) != 0 && (flags & IFF_LOOPBACK) == 0 {
                if addr.sa_family == UInt8(AF_INET) {
                    var hostname = [CChar](repeating: 0, count: Int(NI_MAXHOST))
                    if getnameinfo(ptr.pointee.ifa_addr, socklen_t(addr.sa_len), &hostname, socklen_t(hostname.count), nil, 0, NI_NUMERICHOST) == 0 {
                        let ip = String(cString: hostname)
                        if !ip.hasPrefix("127.") && !ip.hasPrefix("169.254.") {
                            address = ip
                            break
                        }
                    }
                }
            }
        }
        freeifaddrs(ifaddr)
        return address
    }
}
