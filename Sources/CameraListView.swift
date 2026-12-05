import SwiftUI

struct CameraListView: View {
    @ObservedObject var store: CameraStore
    @EnvironmentObject private var engine: Go2RTCManager
    @State private var editingHost: HostDevice?
    @State private var credsTargetHost: HostDevice?

    @State private var showDiscovery = false

    var body: some View {
        Group {
            if store.hosts.isEmpty {
                VStack(spacing: 16) {
                    ContentUnavailableView(
                        "Sin Dispositivos / Hosts",
                        systemImage: "server.rack",
                        description: Text("Añade un Host manualmente o usa el Descubrimiento de Red")
                    )
                    Button {
                        showDiscovery = true
                    } label: {
                        Label("Descubrir Dispositivos en la Red", systemImage: "network")
                    }
                    .buttonStyle(.borderedProminent)
                }
            } else {
                List {
                    Section {
                        HStack {
                            Spacer()
                            Button {
                                showDiscovery = true
                            } label: {
                                Label("Escanear Red Local", systemImage: "network")
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                        }
                    }

                    ForEach(store.hosts) { host in
                        VStack(alignment: .leading, spacing: 12) {
                            HStack(spacing: 10) {
                                ZStack {
                                    Circle()
                                        .fill(.blue.opacity(0.15))
                                        .frame(width: 32, height: 32)
                                    Image(systemName: host.channels.count > 1 ? "server.rack" : "camera.fill")
                                        .foregroundStyle(.blue)
                                        .font(.system(size: 14, weight: .bold))
                                }

                                VStack(alignment: .leading, spacing: 2) {
                                    HStack(spacing: 6) {
                                        Text(host.name)
                                            .font(.headline)
                                            .fontWeight(.bold)
                                        Text("· \(host.channels.count) \(host.channels.count == 1 ? "canal" : "canales")")
                                            .font(.subheadline)
                                            .foregroundStyle(.secondary)
                                    }
                                    Text("\(host.brand.label) — \(host.host):\(host.port)")
                                        .font(.caption)
                                        .foregroundStyle(.tertiary)
                                }

                                Spacer()

                                HStack(spacing: 8) {
                                    Button {
                                        editingHost = host
                                    } label: {
                                        Label("Editar", systemImage: "pencil")
                                    }
                                    .buttonStyle(.bordered)
                                    .controlSize(.small)

                                    Button(role: .destructive) {
                                        store.removeHost(host)
                                        sync()
                                    } label: {
                                        Image(systemName: "trash")
                                    }
                                    .buttonStyle(.bordered)
                                    .controlSize(.small)
                                }
                            }

                            if !host.channels.isEmpty {
                                LazyVStack(spacing: 6) {
                                    ForEach(host.channels) { channel in
                                        HStack(spacing: 10) {
                                            Image(systemName: "video.fill")
                                                .font(.caption)
                                                .foregroundStyle(.blue.opacity(0.8))

                                            Text(channel.name)
                                                .font(.callout)
                                                .fontWeight(.medium)

                                            Spacer()

                                            Text("Ch \(channel.channelNumber)")
                                                .font(.caption2)
                                                .fontWeight(.semibold)
                                                .padding(.horizontal, 6)
                                                .padding(.vertical, 2)
                                                .background(.white.opacity(0.08), in: Capsule())

                                            Button {
                                                store.removeChannel(from: host.id, channelId: channel.id)
                                                sync()
                                            } label: {
                                                Image(systemName: "xmark.circle.fill")
                                                    .foregroundStyle(.secondary.opacity(0.6))
                                            }
                                            .buttonStyle(.borderless)
                                        }
                                        .padding(.horizontal, 10)
                                        .padding(.vertical, 6)
                                        .background(.white.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                                    }
                                }
                            }
                        }
                        .padding(14)
                        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 12))
                        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(.white.opacity(0.08)))
                        .listRowSeparator(.hidden)
                    }
                }
            }
        }
        .sheet(item: $editingHost) { hostToEdit in
            CameraFormView(store: store, existingHost: hostToEdit, onSaved: sync)
        }
        .sheet(item: $credsTargetHost) { target in
            HostCredentialsView(store: store, host: target, onSaved: sync)
        }
        .sheet(isPresented: $showDiscovery) {
            NetworkDiscoverySheet(store: store) { dev in
                let newHost = HostDevice(
                    name: dev.name,
                    brand: dev.brand,
                    host: dev.ip,
                    port: dev.port,
                    channels: []
                )
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) {
                    editingHost = newHost
                }
            }
        }
    }

    private func sync() {
        Task { await engine.sync(streams: store.gridStreams) }
    }
}

private struct HostCredentialsView: View {
    @ObservedObject var store: CameraStore
    let host: HostDevice
    var onSaved: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var username: String
    @State private var password: String

    init(store: CameraStore, host: HostDevice, onSaved: @escaping () -> Void) {
        self.store = store
        self.host = host
        self.onSaved = onSaved
        _username = State(initialValue: host.username)
        _password = State(initialValue: host.password)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Credenciales de \(host.name)").font(.headline)
            Text("Se aplicarán a la conexión de red (\(host.host)) y a sus \(host.channels.count) canales.")
                .font(.caption)
                .foregroundStyle(.secondary)
            TextField("Usuario", text: $username)
            SecureField("Contraseña", text: $password)
            HStack {
                Spacer()
                Button("Cancelar") { dismiss() }
                    .buttonStyle(.bordered)
                Button("Guardar") {
                    store.updateCredentials(hostId: host.id, username: username, password: password)
                    onSaved()
                    dismiss()
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .padding()
        .frame(width: 360)
    }
}
