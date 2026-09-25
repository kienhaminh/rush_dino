import AppKit
import RushDinoCore
import SwiftUI

/// Operator turn: a muted card aligned right. Actions sit on the meta line
/// and fade in on hover, so they never shift the transcript.
struct UserTurn: View {
    let message: ChatMessage
    /// Set on the latest user turn while the composer is free.
    var edit: (() -> Void)?

    @State private var hovering = false

    var body: some View {
        VStack(alignment: .trailing, spacing: 6) {
            HStack(spacing: 6) {
                TurnActions(visible: hovering) {
                    CopyButton(text: message.content)
                    if let edit {
                        TurnActionButton(symbol: "pencil", help: "Edit in composer", action: edit)
                    }
                }
                Meta(text: message.createdAt.map { "you · \(shortTime($0))" } ?? "you")
            }
            Text(message.content)
                .font(.system(size: Theme.body))
                .lineSpacing(3)
                .textSelection(.enabled)
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .card(fill: Theme.muted)
                .frame(maxWidth: Theme.turnWidth, alignment: .trailing)
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
    }
}

/// Agent turn: meta line, moss rule, markdown body, then its tool lines.
struct AssistantTurn: View {
    let message: ChatMessage
    let tools: [ChatMessage]
    /// Non-nil while this turn is the live run.
    let streamingSince: Date?
    var stopped = false
    /// Set on the latest finished turn: sends the prompt that produced it again.
    var askAgain: (() -> Void)?

    @State private var pulse = false
    @State private var hovering = false

    private var hasContent: Bool {
        !message.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                label
                if streamingSince == nil {
                    TurnActions(visible: hovering) {
                        if hasContent { CopyButton(text: message.content) }
                        if let askAgain {
                            TurnActionButton(
                                symbol: "arrow.clockwise",
                                help: "Ask again (sends your last message as a new turn)",
                                action: askAgain
                            )
                        }
                    }
                }
            }
            HStack(alignment: .top, spacing: 12) {
                Capsule()
                    .fill(stopped ? Theme.ash : Theme.moss)
                    .frame(width: 2)
                    .opacity(streamingSince != nil ? (pulse ? 1 : 0.35) : 1)
                    .animation(
                        streamingSince != nil
                            ? .easeInOut(duration: 0.8).repeatForever(autoreverses: true) : .default,
                        value: pulse
                    )
                    .onAppear { pulse = streamingSince != nil }
                    .onChange(of: streamingSince == nil) { pulse = streamingSince != nil }
                if hasContent {
                    MarkdownText(source: message.content)
                        .frame(maxWidth: Theme.turnWidth, alignment: .leading)
                } else {
                    Color.clear.frame(height: 18)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            if !tools.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(tools) { ToolEventRow(message: $0) }
                }
                .padding(.top, 4)
            }
        }
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
    }

    @ViewBuilder private var label: some View {
        if let streamingSince {
            TimelineView(.periodic(from: streamingSince, by: 1)) { context in
                let seconds = max(0, Int(context.date.timeIntervalSince(streamingSince)))
                Meta(text: String(format: "rushdino · %d:%02d", seconds / 60, seconds % 60))
            }
        } else {
            let time = message.createdAt.map { " · \(shortTime($0))" } ?? ""
            Meta(text: "rushdino\(time)\(stopped ? " · stopped" : "")")
        }
    }
}

/// Inline mono line for tool activity; the glyph encodes completion.
struct ToolEventRow: View {
    let message: ChatMessage

    var body: some View {
        let running = message.content.hasSuffix("running")
        HStack(spacing: 8) {
            Text(running ? "…" : "✓")
                .font(.system(size: Theme.micro, weight: .semibold, design: .monospaced))
                .foregroundStyle(running ? Theme.amber : Theme.moss)
            Meta(text: message.content)
        }
        .padding(.leading, 14)
    }
}

/// Hover-revealed action strip. Hidden actions stay in layout (and out of
/// hit testing) so hovering never moves the text.
private struct TurnActions<Content: View>: View {
    let visible: Bool
    @ViewBuilder let content: Content

    var body: some View {
        HStack(spacing: 2) { content }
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
            Image(systemName: symbol)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(Theme.ash)
                .frame(width: 22, height: 18)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(help)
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

/// RFC3339-ish timestamps collapse to HH:MM; anything else passes through.
func shortTime(_ timestamp: String) -> String {
    let chars = Array(timestamp)
    if chars.count >= 16, chars[4] == "-", chars[7] == "-", chars[10] == "T" || chars[10] == " " {
        return String(chars[11..<16])
    }
    return timestamp
}
