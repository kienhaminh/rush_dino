import AppKit
import RushDinoCore
import SwiftUI

/// Operator turn: an accent bubble aligned right with actions beside it.
struct UserTurn: View {
    let message: ChatMessage
    var maxBubbleWidth = Theme.turnWidth
    var speaker = "you"
    var edit: (() -> Void)?
    /// Set when this turn got no reply; opens the trace of the failed run.
    var openTrace: (() -> Void)?

    @State private var hover = TurnHover()

    var body: some View {
        HStack(alignment: .bottom, spacing: 6) {
            TurnActions(hover: hover) {
                if speaker != "you" { Meta(text: speaker) }
                if let createdAt = message.createdAt { Meta(text: shortTime(createdAt)) }
                CopyButton(text: message.content, hover: hover)
                if let edit {
                    TurnActionButton(icon: .pen, hover: hover, help: "Edit", action: edit)
                }
                if let openTrace {
                    TurnActionButton(
                        icon: .trace,
                        hover: hover,
                        help: "No reply. Open trace",
                        action: openTrace
                    )
                }
            }
            Text(displayContent)
                .font(.system(size: Theme.body))
                .lineSpacing(5)
                .foregroundStyle(Theme.text)
                .tint(Theme.accentText)
                .textSelection(.enabled)
                .accessibilityLabel("\(speaker == "you" ? "You" : speaker): \(message.content)")
                .frame(width: needsFullWidth ? max(0, maxBubbleWidth - 30) : nil, alignment: .leading)
                .padding(.horizontal, 15)
                .padding(.vertical, 12.5)
                .background(Theme.accentSurface, in: UnevenRoundedRectangle(cornerRadii: .init(
                    topLeading: 12, bottomLeading: 12, bottomTrailing: 4, topTrailing: 12
                )))
                .frame(maxWidth: maxBubbleWidth, alignment: .trailing)
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .contentShape(Rectangle())
        .onHover { hover.inside = $0 }
    }

    private var needsFullWidth: Bool {
        let font = NSFont.systemFont(ofSize: Theme.body)
        return message.content.components(separatedBy: .newlines).contains {
            ($0 as NSString).size(withAttributes: [.font: font]).width > maxBubbleWidth - 30
        }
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

/// Agent reply to one operator message: prose and folded tool steps in order.
struct AgentTurnView: View {
    let turn: AgentTurn
    /// Non-nil while this turn is the live run.
    let streamingSince: Date?
    var stopped = false
    /// Set on the latest finished turn: sends the prompt that produced it again.
    var askAgain: (() -> Void)?
    var openTrace: (() -> Void)?
    var inspectTask: ((String, String?) -> Void)?
    var finalOnly = false
    var maxBubbleWidth = Theme.turnWidth

    @State private var hover = TurnHover()

    private var live: Bool { streamingSince != nil }

    private var thinking: Bool {
        live && !turn.endsWithText && !turn.steps.contains { $0.state == .running }
    }

    private var visibleSegments: [AgentTurn.Segment] {
        guard finalOnly else { return turn.segments }
        guard stopped || turn.endsWithText else { return [] }
        return turn.segments.last(where: {
            if case .text = $0 { return true }
            return false
        }).map { [$0] } ?? []
    }

    private var visibleText: String {
        visibleSegments.compactMap {
            if case .text(let message) = $0 { return message.content }
            return nil
        }.joined(separator: "\n\n")
    }

    var body: some View {
        Group {
            if finalOnly { finalReply }
            else { detailedReply }
        }
        .contentShape(Rectangle())
        .onHover { hover.inside = $0 }
    }

    private var finalReply: some View {
        HStack(alignment: .bottom, spacing: 6) {
            VStack(alignment: .leading, spacing: 8) {
                if !visibleText.isEmpty {
                    MarkdownText(source: visibleText, lineSpacing: 5)
                        .accessibilityLabel("RushDino: \(visibleText)")
                }
                if stopped || visibleText.isEmpty {
                    HStack(spacing: 8) {
                        Circle().fill(Theme.textSubtle).frame(width: 6, height: 6)
                        Text(terminalLabel)
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.textMuted)
                        if let openTrace {
                            Button("Open trace", action: openTrace)
                                .buttonStyle(.textLink).controlSize(.small)
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 15)
            .padding(.vertical, 12.5)
            .background(Theme.fill, in: UnevenRoundedRectangle(cornerRadii: .init(
                topLeading: 12, bottomLeading: 4, bottomTrailing: 12, topTrailing: 12
            )))
            .frame(maxWidth: maxBubbleWidth, alignment: .leading)
            turnActions
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var terminalLabel: String {
        let state = stopped ? "Stopped" : turn.steps.isEmpty ? "No reply" : "Done"
        guard !turn.steps.isEmpty else { return state }
        return "\(state) · \(turn.steps.count) \(turn.steps.count == 1 ? "step" : "steps")"
    }

    private var detailedReply: some View {
        let actionAnchor = turn.segments.last { segment in
            if case .text = segment { return true }
            return false
        }?.id

        return VStack(alignment: .leading, spacing: 8) {
            ForEach(visibleSegments) { segment in
                switch segment {
                case .text(let message):
                    HStack(alignment: .bottom, spacing: 6) {
                        MarkdownText(source: message.content, lineSpacing: 5)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 15)
                            .padding(.vertical, 12.5)
                            .background(Theme.fill, in: UnevenRoundedRectangle(cornerRadii: .init(
                                topLeading: 12, bottomLeading: 4, bottomTrailing: 12, topTrailing: 12
                            )))
                            .frame(maxWidth: maxBubbleWidth, alignment: .leading)
                        if !live, segment.id == actionAnchor {
                            turnActions
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                case .steps(let steps):
                    ToolStepsView(steps: steps, live: live, inspectTask: inspectTask)
                }
            }
            if thinking { ThinkingIndicator() }
            if !live && (visibleSegments.isEmpty || stopped || actionAnchor == nil) {
                HStack(spacing: 6) {
                    if visibleSegments.isEmpty {
                        Meta(text: stopped ? "Stopped before replying." : "No reply.")
                    } else if stopped {
                        Meta(text: "Stopped")
                    }
                    if visibleSegments.isEmpty || actionAnchor == nil { turnActions }
                }
            }
        }
        .contentShape(Rectangle())
        .onHover { hover.inside = $0 }
    }

    @ViewBuilder private var turnActions: some View {
        TurnActions(hover: hover) {
            if !visibleText.isEmpty { CopyButton(text: visibleText, hover: hover) }
            if let askAgain {
                TurnActionButton(
                    icon: .refresh,
                    hover: hover,
                    help: "Ask again",
                    action: askAgain
                )
            }
            if let openTrace {
                TurnActionButton(icon: .trace, hover: hover, help: "Trace", action: openTrace)
            }
            if let repliedAt = turn.repliedAt { Meta(text: shortTime(repliedAt)) }
        }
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

/// Pointer and keyboard state shared by one turn's action strip.
@Observable
private final class TurnHover {
    var inside = false
    var focusedActions = Set<String>()
}

/// Hidden actions reserve only horizontal layout and reveal on hover or focus.
private struct TurnActions<Content: View>: View {
    let hover: TurnHover
    @ViewBuilder let content: Content

    var body: some View {
        let visible = hover.inside || !hover.focusedActions.isEmpty
        HStack(spacing: 2) { content }
            .opacity(visible ? 1 : 0)
            .allowsHitTesting(visible)
            .animation(.easeOut(duration: 0.12), value: visible)
    }
}

private struct TurnActionButton: View {
    let icon: AppIcon.Name
    let hover: TurnHover
    let help: String
    let action: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        Button(action: action) {
            AppIcon(icon, size: 13)
        }
        .buttonStyle(.icon)
        .controlSize(.mini)
        .hoverHint(help)
        .accessibilityLabel(help)
        .focused($focused)
        .onChange(of: focused) { _, focused in
            if focused { hover.focusedActions.insert(icon.rawValue) }
            else { hover.focusedActions.remove(icon.rawValue) }
        }
    }
}

private struct CopyButton: View {
    let text: String
    let hover: TurnHover
    @State private var copied = false
    @FocusState private var focused: Bool

    var body: some View {
        Button(action: copy) {
            if copied {
                AppIcon(.check, size: 11)
            } else {
                AppIcon(.copy, size: 13)
            }
        }
        .buttonStyle(.icon)
        .controlSize(.mini)
        .hoverHint("Copy")
        .accessibilityLabel(copied ? "Copied" : "Copy")
        .focused($focused)
        .onChange(of: focused) { _, focused in
            if focused { hover.focusedActions.insert("copy") }
            else { hover.focusedActions.remove("copy") }
        }
    }

    private func copy() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        copied = true
        Task {
            try? await Task.sleep(for: .seconds(1.5))
            copied = false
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
