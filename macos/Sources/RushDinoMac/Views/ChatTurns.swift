import AppKit
import RushDinoCore
import SwiftUI

/// Operator turn: a muted card aligned right. Actions sit on the meta line
/// and fade in on hover, so they never shift the transcript.
struct UserTurn: View {
    let message: ChatMessage
    var speaker = "you"
    /// Set on the latest user turn while the composer is free.
    var edit: (() -> Void)?
    /// Set when this turn got no reply; opens the trace of the failed run.
    var openTrace: (() -> Void)?

    @State private var hover = TurnHover()

    var body: some View {
        VStack(alignment: .trailing, spacing: 6) {
            HStack(spacing: 6) {
                TurnActions(hover: hover, pinned: openTrace != nil) {
                    CopyButton(text: message.content)
                    if let edit {
                        TurnActionButton(symbol: "pencil", help: "Edit", action: edit)
                    }
                    if let openTrace {
                        TurnActionButton(
                            symbol: "point.3.connected.trianglepath.dotted",
                            help: "No reply. Open trace",
                            action: openTrace
                        )
                    }
                }
                Meta(text: message.createdAt.map { "\(speaker) · \(shortTime($0))" } ?? speaker)
            }
            Text(displayContent)
                .font(.system(size: Theme.body))
                .lineSpacing(3)
                .foregroundStyle(Theme.onAccent)
                .tint(Theme.onAccent)
                .textSelection(.enabled)
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .background(Theme.accent, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
                .frame(maxWidth: Theme.turnWidth, alignment: .trailing)
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .contentShape(Rectangle())
        .onHover { hover.inside = $0 }
    }

    private var displayContent: AttributedString {
        guard message.content.contains("](rushdino://projects/"),
              let linked = try? AttributedString(
                markdown: message.content,
                options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)
              ) else { return AttributedString(message.content) }
        return linked
    }
}

/// Agent reply to one operator message: prose and folded tool steps in the
/// order they happened, with hover actions underneath.
struct AgentTurnView: View {
    let turn: AgentTurn
    /// Non-nil while this turn is the live run.
    let streamingSince: Date?
    var stopped = false
    /// Set on the latest finished turn: sends the prompt that produced it again.
    var askAgain: (() -> Void)?
    var openTrace: (() -> Void)?
    var inspectTask: ((String, String?) -> Void)?

    @State private var hover = TurnHover()

    private var live: Bool { streamingSince != nil }

    private var thinking: Bool {
        live && !turn.endsWithText && !turn.steps.contains { $0.state == .running }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(turn.segments) { segment in
                switch segment {
                case .text(let message):
                    MarkdownText(source: message.content)
                        .frame(maxWidth: .infinity, alignment: .leading)
                case .steps(let steps):
                    ToolStepsView(steps: steps, live: live, inspectTask: inspectTask)
                }
            }
            if thinking { ThinkingIndicator() }
            if !live {
                HStack(spacing: 6) {
                    if let repliedAt = turn.repliedAt { Meta(text: shortTime(repliedAt)) }
                    if turn.segments.isEmpty {
                        Meta(text: stopped ? "Stopped before replying." : "No reply.")
                    } else if stopped {
                        Meta(text: "· stopped")
                    }
                    TurnActions(hover: hover) {
                        if !turn.text.isEmpty { CopyButton(text: turn.text) }
                        if let openTrace {
                            TurnActionButton(
                                symbol: "point.3.connected.trianglepath.dotted",
                                help: "Open trace",
                                action: openTrace
                            )
                        }
                        if let askAgain {
                            TurnActionButton(
                                symbol: "arrow.clockwise",
                                help: "Ask again",
                                action: askAgain
                            )
                        }
                    }
                }
                .padding(.top, -6)
            }
        }
        .contentShape(Rectangle())
        .onHover { hover.inside = $0 }
    }
}

private struct ThinkingIndicator: View {
    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.4)) { context in
            let phase = Int(context.date.timeIntervalSinceReferenceDate / 0.4) % 4
            Text("Thinking" + String(repeating: ".", count: phase))
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
        }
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
    var pinned = false
    @ViewBuilder let content: Content

    var body: some View {
        let visible = pinned || hover.inside
        HStack(spacing: 2) { content }
            .id(visible)
            .opacity(visible ? 1 : 0)
            .allowsHitTesting(visible)
            .animation(.easeOut(duration: 0.12), value: visible)
    }
}

private struct TurnActionButton: View {
    let symbol: String
    let help: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 11, weight: .medium))
        }
        .buttonStyle(.icon)
        .controlSize(.mini)
        .hoverHint(help)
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

private let rfc3339 = ISO8601DateFormatter()

/// RFC3339 timestamps become local HH:MM; other RFC3339-ish text keeps its
/// own HH:MM; anything else passes through.
func shortTime(_ timestamp: String) -> String {
    let wholeSeconds = timestamp.replacingOccurrences(of: #"\.\d+"#, with: "", options: .regularExpression)
    if let date = rfc3339.date(from: wholeSeconds) {
        return date.formatted(date: .omitted, time: .shortened)
    }
    let chars = Array(timestamp)
    if chars.count >= 16, chars[4] == "-", chars[7] == "-", chars[10] == "T" || chars[10] == " " {
        return String(chars[11..<16])
    }
    return timestamp
}
