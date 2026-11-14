import Foundation

/// Launch steps in order, each owning a share of the splash's fill.
enum BootStep: Int, CaseIterable {
    case server, conversations, profiles, history, chat, ready

    private static let starts: [Double] = [0, 0.6, 0.75, 0.87, 0.94, 1]

    var label: String {
        switch self {
        case .server: "Starting the local server…"
        case .conversations: "Loading conversations…"
        case .profiles: "Loading model profiles…"
        case .history: "Loading chat history…"
        case .chat: "Connecting chat…"
        case .ready: "Ready"
        }
    }

    /// Fill `elapsed` seconds into this step: it eases toward the next step's
    /// share without reaching it, so a slow step never looks finished.
    func progress(after elapsed: TimeInterval) -> Double {
        guard self != .ready else { return 1 }
        let start = Self.starts[rawValue]
        let end = Self.starts[rawValue + 1]
        let pace = self == .server ? 1.2 : 0.3
        return start + (end - start) * (1 - exp(-max(elapsed, 0) / pace))
    }
}
