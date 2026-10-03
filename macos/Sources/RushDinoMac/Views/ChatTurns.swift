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
    /// Bubbles take a share of the transcript width, up to a cap, so the two sides stagger.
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
        HStack(alignment: .bottom, spacing: 6) {
            Spacer(minLength: 0)
            TurnActions(hover: hover) {
                if let time = message.createdAt.map(shortTime) { TurnTime(text: time) }
                CopyButton(text: message.content)
                if let edit {
                    TurnActionButton(symbol: "pencil", help: "Edit", action: edit)
                }
            }
            .padding(.bottom, 3)
            Text(displayContent)
                .font(.system(size: 14))
                .lineSpacing(4)
                .foregroundStyle(Theme.text)
                .tint(Theme.accentText)
                .textSelection(.enabled)
                .padding(.horizontal, 15)
                .padding(.vertical, 10)
                .background(Theme.accentSurface, in: bubbleShape(tail: .trailing))
                .bubbleWidth(share: 0.74, cap: 480, alignment: .trailing)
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

/// Agent reply to one operator message: the finished prose in a bubble on the left, with its
/// actions beside it on hover. While the run is live the turn is a single status bubble.
struct AgentTurnView: View {
    let turn: AgentTurn
    /// Non-nil while this turn is the live run.
    let streamingSince: Date?
    var stopped = false
    /// Set on the latest finished turn: sends the prompt that produced it again.
    var askAgain: (() -> Void)?
    var openTrace: (() -> Void)?

    @State private var hover = TurnHover()

    var body: some View {
        if let streamingSince {
            WorkingBubble(steps: turn.steps, since: streamingSince)
        } else {
            reply
        }
    }

    private var stepCount: Int { turn.steps.count }

    private var reply: some View {
        HStack(alignment: .bottom, spacing: 6) {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(turn.segments) { segment in
                    if case .text(let message) = segment {
                        MarkdownText(source: message.content, bodySize: 14)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                if let outcome {
                    TurnOutcome(text: outcome, openTrace: openTrace)
                }
            }
            .padding(.horizontal, 15)
            .padding(.vertical, 10)
            .background(Theme.fill, in: bubbleShape(tail: .leading))
            .bubbleWidth(share: 0.8, cap: 540, alignment: .leading)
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
            .padding(.bottom, 3)
            Spacer(minLength: 0)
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

/// The one bubble a live run shows: the current step, how far it got, how long it has run, and
/// the steps so far behind a disclosure.
struct WorkingBubble: View {
    let steps: [ToolStep]
    let since: Date
    @State private var expanded = false

    private var current: String {
        if let running = steps.last(where: { $0.state == .running }) { return "Running \(running.name)…" }
        return steps.isEmpty ? "Thinking…" : "Writing the reply…"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button {
                withAnimation(.easeOut(duration: 0.15)) { expanded.toggle() }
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

/// The agent is waiting on the operator: one amber bubble per request.
struct DecisionBubble: View {
    let title: String
    let detail: String
    let review: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Circle().fill(Theme.attentionFill).frame(width: 6, height: 6)
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(.system(size: 13.5, weight: .semibold))
                Text(detail)
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textMuted)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            Button("Review", action: review)
                .controlSize(.small)
        }
        .padding(.vertical, 8)
        .padding(.leading, 15)
        .padding(.trailing, 8)
        .background(Theme.attentionSurface, in: bubbleShape(tail: .leading))
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(title): needs your decision")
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

/// "Today", "Yesterday" or a short date for the day a timestamp falls on; nil when it does not parse.
func dayLabel(_ timestamp: String) -> String? {
    let wholeSeconds = timestamp.replacingOccurrences(of: #"\.\d+"#, with: "", options: .regularExpression)
    guard let date = rfc3339.date(from: wholeSeconds) else { return nil }
    if Calendar.current.isDateInToday(date) { return "Today" }
    if Calendar.current.isDateInYesterday(date) { return "Yesterday" }
    return date.formatted(.dateTime.day().month(.abbreviated))
}
