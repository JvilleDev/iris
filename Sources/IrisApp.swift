import SwiftUI

@main
struct IrisApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @StateObject private var log: EventLog
    @StateObject private var engine: Go2RTCManager

    init() {
        let log = EventLog()
        _log = StateObject(wrappedValue: log)
        _engine = StateObject(wrappedValue: Go2RTCManager(log: log))
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(log)
                .environmentObject(engine)
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}
