import SwiftUI

struct RootView: View {
    @EnvironmentObject private var engine: Go2RTCManager
    @EnvironmentObject private var log: EventLog
    @StateObject private var store = CameraStore()
    @State private var showHistory = false
    @State private var activeErrorEvent: AppEvent?
    @State private var showToast = false
    @State private var hideTask: Task<Void, Never>?

    var body: some View {
        TabView {
            MainVMSView(store: store)
                .tabItem { Label("En vivo", systemImage: "video") }
            CameraListView(store: store)
                .tabItem { Label("Dispositivos", systemImage: "server.rack") }
        }
        .navigationTitle("Iris")
        .preferredColorScheme(.dark)
        .overlay(alignment: .top) {
            if let event = activeErrorEvent, showToast {
                EventBanner(event: event) {
                    withAnimation(.spring(response: 0.35, dampingFraction: 0.8)) {
                        showToast = false
                    }
                }
                .padding(.top, 12)
                .transition(.move(edge: .top).combined(with: .opacity))
                .zIndex(100)
            }
        }
        .toolbar {
            ToolbarItem(placement: .status) {
                Text(engine.status)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            ToolbarItem(placement: .primaryAction) {
                Button {
                    showHistory = true
                } label: {
                    Label("Eventos", systemImage: "bell")
                }
            }
        }
        .sheet(isPresented: $showHistory) {
            EventHistoryView(log: log)
        }
        .onChange(of: log.latest) { _, new in
            // Mostrar única y exclusivamente eventos de tipo ERROR en el Toast Banner
            guard let new, new.level == .error else { return }
            Task { @MainActor in
                activeErrorEvent = new
                withAnimation(.spring(response: 0.35, dampingFraction: 0.8)) {
                    showToast = true
                }
            }
            hideTask?.cancel()
            hideTask = Task {
                try? await Task.sleep(nanoseconds: 4_000_000_000)
                if !Task.isCancelled {
                    await MainActor.run {
                        withAnimation(.spring(response: 0.35, dampingFraction: 0.8)) {
                            showToast = false
                        }
                    }
                }
            }
        }
        .onAppear {
            store.log = log
            engine.startEngine()
            sync()
        }
    }

    private func sync() {
        Task { await engine.sync(streams: store.gridStreams) }
    }
}

private struct EventBanner: View {
    let event: AppEvent
    var onDismiss: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "xmark.octagon.fill")
                .foregroundStyle(.red)
                .font(.system(size: 14, weight: .bold))
            Text(event.message)
                .font(.subheadline)
                .foregroundStyle(.white)
                .lineLimit(2)
                .multilineTextAlignment(.leading)
            Button(action: onDismiss) {
                Image(systemName: "xmark.circle.fill")
                    .foregroundStyle(.white.opacity(0.6))
            }
            .buttonStyle(.borderless)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(.black.opacity(0.85), in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.red.opacity(0.3), lineWidth: 1))
        .shadow(color: .black.opacity(0.4), radius: 8, x: 0, y: 4)
        .frame(maxWidth: 560) // max-w equivalente al 80% aprox de contenedores estándar
        .padding(.horizontal, 24)
    }
}

private struct EventHistoryView: View {
    @ObservedObject var log: EventLog
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Eventos y Logs").font(.headline)
                Spacer()
                Button("Cerrar") { dismiss() }
            }
            .padding()
            Divider()
            if log.events.isEmpty {
                ContentUnavailableView("Sin eventos registrados", systemImage: "bell.slash")
            } else {
                List(log.events.reversed()) { event in
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: icon(for: event.level))
                            .foregroundStyle(color(for: event.level))
                        Text(event.message)
                        Spacer()
                        Text(event.date, format: .dateTime.hour().minute().second())
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
        .frame(width: 520, height: 360)
    }
}

private func icon(for level: EventLevel) -> String {
    switch level {
    case .info: return "info.circle"
    case .warning: return "exclamationmark.triangle"
    case .error: return "xmark.octagon"
    }
}

private func color(for level: EventLevel) -> Color {
    switch level {
    case .info: return .secondary
    case .warning: return .orange
    case .error: return .red
    }
}
