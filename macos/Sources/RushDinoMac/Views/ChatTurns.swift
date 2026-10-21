import AppKit
import RushDinoCore
import SwiftUI

/// Chat bubble: 12 pt corners, 4 pt on the corner that points at the speaker.
func bubbleShape(tail: HorizontalEdge) -> UnevenRoundedRectangle {
    UnevenRoundedRectangle(
        topLeadingRadius: 12,
        bottomLeadingRadius: tail == .leading ? 4 : 12,
        bottomTrailingRadius: tail == .trailing ? 4 : 12,
        topTrailingRadius: 12
    )
}

private extension View {
    /// User bubbles use a share of the reading column with a fixed upper bound.
    func bubbleWidth(share: Double, cap: CGFloat, alignment: Alignment) -> some View {
        containerRelativeFrame(.horizontal, alignment: alignment) { width, _ in min(width * share, cap) }
    }
}

/// Operator turn: a tinted bubble on the right. Time and actions sit beside it on hover,
/// in the empty space, so they never shift the transcript.
struct UserTurn: View {
    let message: ChatMessage
    /// Names the sender when the turn is not the operator's own (a Telegram participant).
    var speaker: String?
    /// Set on the latest user turn while the composer is free.
    var edit: (() -> Void)?

    @State private var hover = TurnHover()

    var body: some View {
        VStack(alignment: .trailing, spacing: 3) {
            if let speaker {
                Text(speaker)
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.trailing, 4)
            }
            row
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }

    private var row: some View {
        VStack(alignment: .trailing, spacing: 3) {
            Text(displayContent)
                .font(.system(size: Theme.body))
                .lineSpacing(4)
                .foregroundStyle(Theme.text)
                .tint(Theme.accentText)
                .textSelection(.enabled)
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
                .background(Theme.accentSurface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
                .bubbleWidth(share: 0.88, cap: 672, alignment: .trailing)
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
        .accessibilityLabel("\(speaker ?? "You"): \(message.content)")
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

/// Agent reply to one operator message, as on the Scenarios page: a "Working" header with its
/// steps while the run is live, folded to "Worked for Ns" once done, above the reply as open text.
struct AgentTurnView: View {
    let turn: AgentTurn
    var store: AppStore?
    var conversationID: String?
    /// Non-nil while this turn is the live run.
    let streamingSince: Date?
    var stopped = false
    /// How long the finished turn worked, from the question to its last reply.
    var worked: TimeInterval?
    /// Set on the latest finished turn: sends the prompt that produced it again.
    var askAgain: (() -> Void)?
    var openTrace: (() -> Void)?

    @State private var hover = TurnHover()
    /// How long the run took when it finished here; live replies have no timestamps until reload.
    @State private var ranFor: TimeInterval?

    var body: some View {
        let took = worked ?? ranFor
        VStack(alignment: .leading, spacing: 0) {
            if streamingSince != nil || took != nil || stepCount > 0 {
                TurnTrace(steps: turn.steps, since: streamingSince, worked: took, stopped: stopped)
                    .padding(.top, 4)
            }
            if streamingSince == nil || !turn.text.isEmpty { reply }
        }
        .onChange(of: streamingSince) { since, _ in
            if let since { ranFor = Date().timeIntervalSince(since) }
        }
    }

    private var stepCount: Int { turn.steps.count }

    private var reply: some View {
        VStack(alignment: .leading, spacing: 3) {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(turn.segments) { segment in
                    if case .text(let message) = segment {
                        let inlinePanel = message.panel.flatMap { panel in
                            panel.supportsNativeRenderer && !message.id.isEmpty && store?.api != nil ? panel : nil
                        }
                        let text = inlinePanel.map { $0.explanation(in: message.content) } ?? message.content
                        VStack(alignment: .leading, spacing: 6) {
                            if !text.isEmpty {
                                MarkdownText(source: text, bodySize: Theme.body)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            if let panel = inlinePanel, let store, let conversationID {
                                OpenUIInlinePanel(
                                    store: store,
                                    conversationID: conversationID,
                                    messageID: message.id,
                                    panel: panel
                                )
                            }
                        }
                    }
                }
                if let outcome {
                    TurnOutcome(text: outcome, openTrace: openTrace)
                }
            }
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, alignment: .leading)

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
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .onHover { hover.inside = $0 }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("RushDino: \(turn.text.isEmpty ? outcome ?? "No reply" : turn.text)")
    }

    /// A turn that ended without prose, or was stopped, says how it ended and where to look.
    private var outcome: String? {
        let steps = stepCount == 1 ? "1 step" : "\(stepCount) steps"
        if stopped { return stepCount > 0 ? "Stopped · \(steps)" : "Stopped" }
        if turn.text.isEmpty { return stepCount > 0 ? "Done · \(steps)" : "No reply" }
        return nil
    }
}

private struct TurnOutcome: View {
    let text: String
    var openTrace: (() -> Void)?

    var body: some View {
        HStack(spacing: 8) {
            Circle().strokeBorder(Theme.textSubtle, lineWidth: 1.25).frame(width: 6, height: 6)
            Text(text)
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.textMuted)
            if let openTrace {
                Button("Open trace", action: openTrace)
                    .buttonStyle(.textLink)
                    .font(.system(size: 12.5, weight: .medium))
            }
        }
    }
}

/// The steps behind a turn: open with a running clock while it works, folded to
/// "Worked for Ns" once done. Click the header to open or fold them.
struct TurnTrace: View {
    let steps: [ToolStep]
    /// Set while the run is live.
    var since: Date?
    var worked: TimeInterval?
    var stopped = false
    @State private var toggled: Bool?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var live: Bool { since != nil }
    private var open: Bool { toggled ?? live }

    private var title: String {
        if live { return "Working" }
        let took = worked.map(ChatTranscript.workedLabel)
        if stopped { return took.map { "Stopped after \($0)" } ?? "Stopped" }
        if let took { return "Worked for \(took)" }
        return steps.count == 1 ? "1 step" : "\(steps.count) steps"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Button {
                withAnimation(controlMotion(reduceMotion, 0.2)) { toggled = !open }
            } label: {
                HStack(spacing: 6) {
                    if live {
                        ProgressView().controlSize(.mini).frame(width: 13)
                    } else {
                        Image(systemName: stopped ? "stop.circle" : "checkmark")
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(Theme.icon)
                            .frame(width: 13)
                    }
                    Text(title)
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.textMuted)
                    if let since { Elapsed(since: since) }
                    if !steps.isEmpty {
                        Image(systemName: "chevron.right")
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundStyle(Theme.icon)
                            .rotationEffect(.degrees(open ? 90 : 0))
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(steps.isEmpty)
            .accessibilityLabel(title)
            .accessibilityValue(steps.isEmpty ? "" : open ? "Expanded" : "Collapsed")
            if open && !steps.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(steps) { StepLine(step: $0) }
                }
                .padding(.leading, 19)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
    }
}

private struct StepLine: View {
    let step: ToolStep

    var body: some View {
        HStack(spacing: 8) {
            switch step.state {
            case .running: ProgressView().controlSize(.mini).frame(width: 12)
            case .done: Image(systemName: "checkmark").font(.system(size: 9, weight: .bold)).foregroundStyle(Tone.success.mark).frame(width: 12)
            case .failed: Image(systemName: "xmark").font(.system(size: 9, weight: .bold)).foregroundStyle(Theme.danger).frame(width: 12)
            }
            Text(step.name)
                .font(.system(size: 12.5, design: .monospaced))
                .foregroundStyle(Theme.text)
            if let summary = step.argumentSummary, !summary.isEmpty {
                Text(summary)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
    }
}

private struct Elapsed: View {
    let since: Date

    var body: some View {
        TimelineView(.periodic(from: since, by: 0.5)) { context in
            let seconds = max(context.date.timeIntervalSince(since), 0)
            Text(seconds < 60 ? String(format: "%.1fs", seconds) : "\(Int(seconds) / 60)m \(Int(seconds) % 60)s")
                .font(.system(size: 12, design: .monospaced))
                .monospacedDigit()
                .foregroundStyle(Theme.textSubtle)
        }
    }
}

/// A message that got no reply: says so, and offers a retry and the trace.
struct FailureBubble: View {
    var retry: (() -> Void)?
    var openTrace: (() -> Void)?

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "exclamationmark.circle")
                .font(.system(size: 14))
                .foregroundStyle(Theme.danger)
                .padding(.top, 1)
            VStack(alignment: .leading, spacing: 3) {
                Text("The reply stopped").font(.system(size: 13.5, weight: .semibold))
                Text("Nothing came back for this message, and RushDino will not retry on its own.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textMuted)
                HStack(spacing: 6) {
                    if let retry {
                        Button("Retry", systemImage: "arrow.clockwise", action: retry).controlSize(.small)
                    }
                    if let openTrace {
                        Button("Open trace", action: openTrace).buttonStyle(.textLink).font(.system(size: 12.5, weight: .medium))
                    }
                }
                .padding(.top, 5)
            }
        }
        .padding(.horizontal, 15)
        .padding(.vertical, 10)
        .background(Theme.fill, in: bubbleShape(tail: .leading))
        .bubbleWidth(share: 0.8, cap: 540, alignment: .leading)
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
            .font(.system(size: 11.5))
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
            Image(systemName: symbol).font(.system(size: 12, weight: .medium))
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
