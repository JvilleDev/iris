import SwiftUI

struct CameraFormView: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var engine: Go2RTCManager
    @ObservedObject var store: CameraStore
    let existingHost: HostDevice?
    var onSaved: () -> Void

    @State private var name: String
    @State private var brand: CameraBrand
    @State private var host: String
    @State private var port: String
    @State private var username: String
    @State private var password: String
    @State private var channels: [DeviceChannel]
    @State private var isDiscoveredHost: Bool

    @State private var singleStream: CameraStream = .main
    @State private var singlePath = ""

    @State private var scanning = false
    @State private var scanDone = false
    @State private var scanError: String?

    init(store: CameraStore, existingHost: HostDevice?, onSaved: @escaping () -> Void) {
        self.store = store
        self.existingHost = existingHost
        self.onSaved = onSaved

        if let existingHost {
            _name = State(initialValue: existingHost.name)
            _brand = State(initialValue: existingHost.brand)
            _host = State(initialValue: existingHost.host)
            _port = State(initialValue: existingHost.port == existingHost.brand.defaultPort ? "" : existingHost.port)
            _username = State(initialValue: existingHost.username)
            _password = State(initialValue: existingHost.password)
            _channels = State(initialValue: existingHost.channels)
            _isDiscoveredHost = State(initialValue: !existingHost.host.isEmpty)
        } else {
            _name = State(initialValue: "")
            _brand = State(initialValue: .dahua)
            _host = State(initialValue: "")
            _port = State(initialValue: CameraBrand.dahua.defaultPort)
            _username = State(initialValue: "")
            _password = State(initialValue: "")
            _channels = State(initialValue: [])
            _isDiscoveredHost = State(initialValue: false)
        }
    }

    private var effectivePort: String { port.isEmpty ? brand.defaultPort : port }

    private var canSave: Bool {
        !name.trimmingCharacters(in: .whitespaces).isEmpty && !host.trimmingCharacters(in: .whitespaces).isEmpty
    }

    private var brandBinding: Binding<CameraBrand> {
        Binding(
            get: { brand },
            set: { newValue in
                if port.isEmpty || port == brand.defaultPort {
                    port = newValue.defaultPort
                }
                brand = newValue
            }
        )
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(existingHost == nil ? "Añadir Host / Dispositivo" : "Editar Host / Dispositivo")
                .font(.title3)
                .fontWeight(.semibold)

            Form {
                Section("Host / Dispositivo") {
                    TextField("Nombre", text: $name)
                    Picker("Marca / Protocolo", selection: brandBinding) {
                        ForEach(CameraBrand.allCases) { Text($0.label).tag($0) }
                    }
                }

                Section("Conexión de Red") {
                    TextField("Dirección IP / Host", text: $host)
                        .disabled(isDiscoveredHost)
                    TextField("Puerto (default \(brand.defaultPort))", text: $port)
                        .disabled(isDiscoveredHost)
                    TextField("Usuario", text: $username)
                    SecureField("Contraseña", text: $password)
                }

                Section("Información de Autodescubrimiento") {
                    Text("Al guardar el host con sus credenciales, la app detectará automáticamente todos sus canales en segundo plano.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            .formStyle(.grouped)

            HStack {
                Spacer()
                Button("Cancelar") { dismiss() }
                Button(existingHost == nil ? "Añadir Host" : "Guardar Cambios") { saveHost() }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!canSave)
            }
            if !canSave {
                Text("Ingresa el nombre y la dirección IP del host.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .padding()
        .frame(width: 480, height: 320)
    }

    private func saveHost() {
        let trimmedName = name.trimmingCharacters(in: .whitespaces)
        let trimmedHost = host.trimmingCharacters(in: .whitespaces)

        let targetHostId: UUID

        if let existing = existingHost, store.hosts.contains(where: { $0.id == existing.id }) {
            var updated = existing
            updated.name = trimmedName
            updated.brand = brand
            updated.host = trimmedHost
            updated.port = effectivePort
            updated.username = username
            updated.password = password
            updated.channels = channels
            store.updateHost(updated)
            targetHostId = updated.id
        } else {
            let newHost = HostDevice(
                name: trimmedName,
                brand: brand,
                host: trimmedHost,
                port: effectivePort,
                username: username,
                password: password,
                channels: channels
            )
            store.addHost(newHost)
            targetHostId = newHost.id
        }
        onSaved()
        dismiss()

        // Ejecutar autodescubrimiento en segundo plano usando las credenciales recién guardadas
        Task {
            await store.discoverChannelsForHost(hostId: targetHostId, engine: engine)
        }
    }
}
