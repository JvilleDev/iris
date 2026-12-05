import SwiftUI

struct NetworkDiscoverySheet: View {
    @Environment(\.dismiss) private var dismiss
    @StateObject private var manager = NetworkDiscoveryManager()
    @ObservedObject var store: CameraStore
    var onSelectDevice: (DiscoveredDevice) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack {
                Image(systemName: "network")
                    .font(.title2)
                    .foregroundStyle(.blue)
                VStack(alignment: .leading) {
                    Text("Descubrimiento de Red Local")
                        .font(.headline)
                    Text("Escaneando ONVIF (WS-Discovery) y puertos RTSP en la subred local")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button {
                    Task { await manager.startDiscovery() }
                } label: {
                    Label(manager.isSearching ? "Buscando…" : "Escanear Red", systemImage: "arrow.clockwise")
                }
                .disabled(manager.isSearching)
            }

            Divider()

            HStack(spacing: 12) {
                if manager.isSearching {
                    ProgressView()
                        .controlSize(.small)
                }
                Text(manager.statusMessage)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                Spacer()
                Text("\(manager.discoveredDevices.count) dispositivo(s) encontrado(s)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            if manager.discoveredDevices.isEmpty && !manager.isSearching {
                ContentUnavailableView(
                    "No se encontraron dispositivos",
                    systemImage: "wifi.exclamationmark",
                    description: Text("Presiona 'Escanear Red' para iniciar la búsqueda en la red local.")
                )
                .frame(maxHeight: .infinity)
            } else {
                List(manager.discoveredDevices) { device in
                    HStack {
                        Image(systemName: device.category.iconName)
                            .font(.title3)
                            .foregroundStyle(device.category == .nvr ? .blue : .green)
                            .frame(width: 32)

                        VStack(alignment: .leading, spacing: 2) {
                            Text(device.name)
                               .fontWeight(.semibold)
                            Text("IP: \(device.ip) · Puerto: \(device.port) · \(device.extraInfo)")
                               .font(.caption)
                               .foregroundStyle(.secondary)
                        }

                        Spacer()

                        Button("Añadir Host") {
                            let dev = device
                            dismiss()
                            onSelectDevice(dev)
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                    }
                    .padding(.vertical, 4)
                }
            }

            Spacer()

            HStack {
                Spacer()
                Button("Cerrar") {
                    dismiss()
                }
                .buttonStyle(.bordered)
            }
        }
        .padding()
        .frame(width: 600, height: 450)
        .onAppear {
            Task { await manager.startDiscovery() }
        }
    }
}
