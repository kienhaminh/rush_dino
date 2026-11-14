import RushDinoCore
import SwiftUI

/// Borderless tinted label, e.g. "Awaiting approval".
struct TagLabel: View {
    let text: String
    var tone: Tone = .neutral

    var body: some View {
        Text(text)
            .font(.system(size: 11.5, weight: .semibold))
            .foregroundStyle(tone.text)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(tone == .danger ? Theme.danger.opacity(0.12) : tone.surface, in: Capsule())
    }
}

/// Small grey chip.
struct ChipLabel: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 11))
            .foregroundStyle(Theme.textMuted)
            .padding(.horizontal, 6)
            .frame(height: 18)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
    }
}

/// Centred empty state: icon, title and one explanatory line.
struct EmptyNote: View {
    let symbol: String
    let title: String
    let message: String

    var body: some View {
        VStack(spacing: 8) {
            Image(systemName: symbol)
                .font(.system(size: 24, weight: .light))
                .foregroundStyle(Theme.textSubtle)
            Text(title).font(.system(size: Theme.headline, weight: .semibold)).accessibilityAddTraits(.isHeader)
            Text(message)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 380)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 48)
    }
}

/// Status of a run as a mark; `running` spins.
struct StateMark: View {
    enum Kind { case running, waiting, completed, failed, draft }

    let kind: Kind

    var body: some View {
        switch kind {
        case .running:
            ProgressView().controlSize(.mini).frame(width: 16, height: 16)
        case .waiting:
            Image(systemName: "exclamationmark.circle").foregroundStyle(Theme.attentionFill).frame(width: 16, height: 16)
        case .completed:
            Image(systemName: "checkmark.circle").foregroundStyle(Tone.success.mark).frame(width: 16, height: 16)
        case .failed:
            Image(systemName: "xmark.circle").foregroundStyle(Theme.danger).frame(width: 16, height: 16)
        case .draft:
            Image(systemName: "circle").foregroundStyle(Theme.textSubtle).frame(width: 16, height: 16)
        }
    }
}

enum RunState {
    static func kind(run state: String) -> StateMark.Kind {
        switch state.lowercased() {
        case "queued", "running": .running
        case "awaiting_input", "awaiting_approval", "blocked": .waiting
        case "completed": .completed
        case "failed", "aborted", "cancelled": .failed
        default: .draft
        }
    }

    static func label(_ state: String) -> String {
        let text = state.replacingOccurrences(of: "_", with: " ")
        return text.prefix(1).uppercased() + text.dropFirst()
    }
}
