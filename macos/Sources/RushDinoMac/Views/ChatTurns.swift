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

/// Agent reply to one operator message, with its actions below on hover.
/// While the run is live the turn is a single status bubble.
struct AgentTurnView: View {
    let turn: AgentTurn
    var store: AppStore?
    var conversationID: String?
    /// Non-nil while this turn is the live run.
    let streamingSince: Date?
    var stopped = false
    /// Set on the latest finished turn: sends the prompt that produced it again.
    var askAgain: (() -> Void)?
    var openTrace: (() -> Void)?
    /// Set where the reply is the operator's to rate (Main chat).
    var feedback: ReplyFeedback?

    @State private var hover = TurnHover()
    @State private var correcting = false
    @State private var correction = ""

    var body: some View {
        if let streamingSince {
            WorkingBubble(steps: turn.steps, since: streamingSince)
        } else {
            reply
        }
    }

    private var stepCount: Int { turn.steps.count }

    private var reply: some View {
        VStack(alignment: .leading, spacing: 3) {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(turn.segments) { segment in
                    if case .text(let message) = segment {
                        VStack(alignment: .leading, spacing: 6) {
                            MarkdownText(source: message.content, bodySize: Theme.body)
                                .frame(maxWidth: .infinity, alignment: .leading)
                            if let panel = message.panel, let store, let conversationID {
                                OpenUIPanelButton(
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
                if let feedback {
                    TurnActionButton(
                        symbol: feedback.rating == .up ? "hand.thumbsup.fill" : "hand.thumbsup",
                        help: "Good reply"
                    ) { feedback.rate(.up, nil) }
                    TurnActionButton(
                        symbol: feedback.rating == .down ? "hand.thumbsdown.fill" : "hand.thumbsdown",
                        help: "Bad reply"
                    ) { correcting = true }
                }
                if let askAgain {
                    TurnActionButton(symbol: "arrow.clockwise", help: "Retry", action: askAgain)
                }
                if let openTrace {
                    TurnActionButton(symbol: "point.3.connected.trianglepath.dotted", help: "Trace", action: openTrace)
                }
                if let time = turn.repliedAt.map(shortTime) { TurnTime(text: time) }
            }
            .padding(.leading, 4)
            // Outside the hover strip, whose content is rebuilt when the pointer leaves.
            .popover(isPresented: $correcting, arrowEdge: .bottom) {
                CorrectionForm(correction: $correction) { text in
                    feedback?.rate(.down, text)
                    correction = ""
                    correcting = false
                } cancel: {
                    correcting = false
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .onHover { hover.inside = $0 }
        // Keyed on the reply id: a live turn appears before its reply is saved.
        .task(id: feedback?.messageID) { feedback?.seen() }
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

/// What the Main chat can do with a finished reply: report it displayed and rate it.
struct ReplyFeedback {
    let messageID: String
    let rating: ResponseRating?
    let seen: () -> Void
    let rate: (ResponseRating, String?) -> Void
}

/// 👎 asks what the reply should have said; the answer is optional.
private struct CorrectionForm: View {
    @Binding var correction: String
    let send: (String?) -> Void
    let cancel: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("What should it have said?")
                .font(.system(size: 13, weight: .semibold))
            TextField("Optional correction", text: $correction, axis: .vertical)
                .lineLimit(3...6)
                .textFieldStyle(.roundedBorder)
                .frame(width: 300)
            let problem = ResponseFeedback.correctionProblem(correction)
            Text(problem ?? "Saved as your feedback for this reply.")
                .font(.system(size: 11.5))
                .foregroundStyle(problem == nil ? Theme.textMuted : Theme.danger)
            HStack {
                Spacer()
                Button("Cancel", action: cancel)
                Button("Send") { send(correction) }
                    .keyboardShortcut(.defaultAction)
                    .disabled(problem != nil)
            }
        }
        .padding(14)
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

/// The one bubble a live run shows: the current step, how far it got, how long it has run, and
/// the steps so far behind a disclosure.
struct WorkingBubble: View {
    let steps: [ToolStep]
    let since: Date
    @State private var expanded = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var current: String {
        if let running = steps.last(where: { $0.state == .running }) { return "Running \(running.name)…" }
        return steps.isEmpty ? "Thinking…" : "Writing the reply…"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button {
                withAnimation(controlMotion(reduceMotion, 0.2)) { expanded.toggle() }
            } label: {
                HStack(spacing: 10) {
                    ProgressView().controlSize(.small)
                    Text(current)
                        .font(.system(size: 13.5))
                        .foregroundStyle(Theme.textMuted)
                    if !steps.isEmpty {
                        Text("Step \(steps.count)")
                            .font(.system(size: 13.5))
                            .foregroundStyle(Theme.textMuted)
                    }
                    Elapsed(since: since)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(Theme.icon)
                        .rotationEffect(.degrees(expanded ? 180 : 0))
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Show steps")
            .accessibilityValue(expanded ? "Expanded" : "Collapsed")
            if expanded {
                VStack(alignment: .leading, spacing: 5) {
                    ForEach(steps) { StepLine(step: $0) }
                }
                .padding(.leading, 25)
            }
        }
        .padding(.horizontal, 15)
        .padding(.vertical, 10)
        .background(Theme.fill, in: bubbleShape(tail: .leading))
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("RushDino is working")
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
