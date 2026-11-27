import AppKit
import RushDinoCore
import SwiftUI

/// Chat bubble and ask box: `lg` corners, no border or shadow.
let bubbleShape = RoundedRectangle(cornerRadius: Theme.Radius.lg)

private extension View {
    /// Bubbles use a share of the reading column, at most `Theme.bubble` wide.
    func bubbleWidth(share: Double = 0.8, cap: CGFloat = Theme.bubble, alignment: Alignment) -> some View {
        containerRelativeFrame(.horizontal, alignment: alignment) { width, _ in min(width * share, cap) }
    }
}

/// Operator turn: an accent bubble on the right. Time and actions sit beside it on hover,
/// in the empty space, so they never shift the transcript.
struct UserTurn: View {
    let message: ChatMessage
    /// Set on the latest user turn while the composer is free.
    var edit: (() -> Void)?

    @State private var hover = TurnHover()

    var body: some View {
        row
    }

    private var row: some View {
        VStack(alignment: .trailing, spacing: 3) {
            Text(message.content)
                .font(.ui(Theme.body))
                .lineSpacing(3)
                .foregroundStyle(Theme.onUserBubble)
                .tint(Theme.onUserBubble)
                .textSelection(.enabled)
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(Theme.userBubble, in: bubbleShape)
                .bubbleWidth(alignment: .trailing)
            TurnActions(hover: hover) {
                if let time = message.createdAt.map(shortTime) { TurnTime(text: time) }
                CopyButton(text: message.content)
                if let edit {
                    TurnActionButton(symbol: "pencil", help: "Edit", action: edit)
                }
            }
            .padding(.trailing, 4)
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .contentShape(Rectangle())
        .onHover { hover.inside = $0 }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("You: \(message.content)")
    }
}

/// Agent reply to one operator message: each delivered message in a grey bubble, 4 pt apart. Tool
/// work stays in the trace; a turn without prose says how it ended.
struct AgentTurnView: View {
    let turn: AgentTurn
    /// Set while this turn belongs to the live run: no outcome or actions until it ends.
    var live = false
    /// Set on the latest finished turn: sends the prompt that produced it again.
    var askAgain: (() -> Void)?
    var openTrace: (() -> Void)?

    @State private var hover = TurnHover()

    var body: some View {
        if !live || !turn.text.isEmpty { reply }
    }

    private var reply: some View {
        VStack(alignment: .leading, spacing: 3) {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(turn.replies) { message in
                    MarkdownText(source: message.content, bodySize: Theme.body)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .background(Theme.item, in: bubbleShape)
                        .bubbleWidth(alignment: .leading)
                }
                if let outcome {
                    TurnOutcome(text: outcome, openTrace: openTrace)
                        .padding(.vertical, 6)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            if !live {
                TurnActions(hover: hover) {
                    if !turn.text.isEmpty { CopyButton(text: turn.text) }
                    if let askAgain {
                        TurnActionButton(symbol: "arrow.clockwise", help: "Retry", action: askAgain)
                    }
                    if let openTrace {
                        TurnActionButton(symbol: "point.3.connected.trianglepath.dotted", help: "Trace", action: openTrace)
                    }
                    if let time = turn.repliedAt.map(shortTime) { TurnTime(text: time) }
                }
                .padding(.leading, 4)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .onHover { hover.inside = $0 }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("RushDino: \(turn.text.isEmpty ? outcome ?? "No reply" : turn.text)")
    }

    /// A finished turn that ended without prose says how it ended and where to look.
    private var outcome: String? {
        guard !live, turn.text.isEmpty else { return nil }
        let steps = turn.stepCount == 1 ? "1 step" : "\(turn.stepCount) steps"
        return turn.stepCount > 0 ? "Done · \(steps)" : "No reply"
    }
}

private struct TurnOutcome: View {
    let text: String
    var openTrace: (() -> Void)?

    var body: some View {
        HStack(spacing: 8) {
            Circle().strokeBorder(Theme.textSubtle, lineWidth: 1.25).frame(width: 6, height: 6)
            Text(text)
                .font(.ui(12.5))
                .foregroundStyle(Theme.textMuted)
            if let openTrace {
                Button("Open trace", action: openTrace)
                    .buttonStyle(.textLink)
                    .font(.ui(12.5, .medium))
            }
        }
    }
}

/// Run status, independent of the messages the run has already delivered.
struct WorkingBubble: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 12, paused: reduceMotion)) { context in
            let phase = context.date.timeIntervalSinceReferenceDate
            HStack(spacing: 4) {
                ForEach(0..<3, id: \.self) { index in
                    Circle()
                        .fill(Theme.textSubtle)
                        .frame(width: 6, height: 6)
                        .opacity(reduceMotion ? 0.7 : 0.35 + 0.65 * max(0, sin((phase * 2 - Double(index) * 0.25) * .pi)))
                }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .background(Theme.item, in: bubbleShape)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement()
        .accessibilityLabel("RushDino is working")
    }
}

/// A message that got no reply: says so, and offers a retry and the trace.
struct FailureBubble: View {
    var retry: (() -> Void)?
    var openTrace: (() -> Void)?

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "exclamationmark.circle")
                .font(.ui(14))
                .foregroundStyle(Theme.danger)
                .padding(.top, 1)
            VStack(alignment: .leading, spacing: 3) {
                Text("The reply stopped").font(.ui(Theme.body, .medium))
                Text("Nothing came back for this message, and RushDino will not retry on its own.")
                    .font(.ui(12.5))
                    .foregroundStyle(Theme.textMuted)
                HStack(spacing: 6) {
                    if let retry {
                        Button("Retry", systemImage: "arrow.clockwise", action: retry).controlSize(.small)
                    }
                    if let openTrace {
                        Button("Open trace", action: openTrace).buttonStyle(.textLink).font(.ui(12.5, .medium))
                    }
                }
                .padding(.top, 5)
            }
        }
        .padding(.horizontal, 15)
        .padding(.vertical, 10)
        .background(Theme.item, in: bubbleShape)
        .bubbleWidth(alignment: .leading)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
    }
}

/// Pointer-inside flag of a turn; only its action strip reads it.
@Observable
private final class TurnHover {
    var inside = false
}

/// Hover-revealed action strip. Hidden actions stay in layout (and out of
/// hit testing) so hovering never moves the text.
private struct TurnActions<Content: View>: View {
    let hover: TurnHover
    @ViewBuilder let content: Content

    var body: some View {
        let visible = hover.inside
        HStack(spacing: 1) { content }
            .id(visible)
            .opacity(visible ? 1 : 0)
            .allowsHitTesting(visible)
            .animation(.easeOut(duration: 0.12), value: visible)
    }
}

private struct TurnTime: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.ui(11.5))
            .monospacedDigit()
            .foregroundStyle(Theme.textSubtle)
            .padding(.horizontal, 5)
    }
}

private struct TurnActionButton: View {
    let symbol: String
    let help: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol).font(.ui(12, .medium))
        }
        .buttonStyle(.icon)
        .controlSize(.small)
        .hoverHint(help)
        .accessibilityLabel(help)
    }
}

private struct CopyButton: View {
    let text: String
    @State private var copied = false

    var body: some View {
        TurnActionButton(symbol: copied ? "checkmark" : "doc.on.doc", help: "Copy") {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
            copied = true
            Task {
                try? await Task.sleep(for: .seconds(1.5))
                copied = false
            }
        }
    }
}

/// RFC3339 timestamps become local HH:MM; other RFC3339-ish text keeps its
/// own HH:MM; anything else passes through.
func shortTime(_ timestamp: String) -> String {
    if let date = ServerDate.parse(timestamp, fraction: .dropped) {
        return ServerDate.time(date)
    }
    let chars = Array(timestamp)
    if chars.count >= 16, chars[4] == "-", chars[7] == "-", chars[10] == "T" || chars[10] == " " {
        return String(chars[11..<16])
    }
    return timestamp
}

/// "Today", "Yesterday" or a short date for the day a timestamp falls on; nil when it does not parse.
func dayLabel(_ timestamp: String) -> String? {
    guard let date = ServerDate.parse(timestamp, fraction: .dropped) else { return nil }
    if Calendar.current.isDateInToday(date) { return "Today" }
    if Calendar.current.isDateInYesterday(date) { return "Yesterday" }
    return ServerDate.dayMonth(date)
}
