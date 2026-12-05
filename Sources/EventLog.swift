import Foundation

enum EventLevel: String {
    case info, warning, error
}

struct AppEvent: Identifiable, Equatable {
    let id = UUID()
    let level: EventLevel
    let message: String
    let date = Date()
}

final class EventLog: ObservableObject {
    @Published private(set) var events: [AppEvent] = []
    @Published private(set) var latest: AppEvent?

    func add(_ level: EventLevel, _ message: String) {
        let event = AppEvent(level: level, message: message)
        events.append(event)
        if events.count > 100 {
            events.removeFirst(events.count - 100)
        }
        latest = event
    }
}
