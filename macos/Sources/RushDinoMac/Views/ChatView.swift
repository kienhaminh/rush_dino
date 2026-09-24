import RushDinoCore
import SwiftUI

/// Chat area: turn-structured transcript, pending gates, and composer.
///
/// Turns read like a signed runtime log rather than chat bubbles: a mono
/// metadata line names the speaker, assistant turns carry a moss rule, and
/// tool activity is set inline in mono. While a run is live, the rule pulses
/// and the meta line ticks elapsed time.
///
/// The transcript follows new content like `tail -f`. Scrolling up breaks
/// follow; returning to the bottom (or the "Latest" chip) restores it.
struct ChatView: View {
    @Bindable var store: AppStore
    @FocusState private var composerFocused: Bool
    @State private var follow = true
    @State private var distanceFromBottom: CGFloat = 0
    @State private var userScrolling = false

    /// How close to the bottom (pt) counts as "at the bottom".
    private static let followSlack: CGFloat = 32
    private static let bottomId = "transcript-bottom"

    var body: some View {
        VStack(spacing: 0) {
            ScrollViewReader { proxy in
                ScrollView {
                    transcript
                        .frame(maxWidth: Theme.column)
                        .padding(.horizontal, 24)
                        .padding(.vertical, 24)
                        .frame(maxWidth: .infinity)
                    Color.clear.frame(height: 1).id(Self.bottomId)
                }
                .modifier(FollowTracking(
                    follow: $follow,
                    distanceFromBottom: $distanceFromBottom,
                    userScrolling: $userScrolling,
                    slack: Self.followSlack
                ))
                .onChange(of: store.messages.last?.content) { pin(proxy) }
                .onChange(of: store.messages.count) { pin(proxy) }
                .onChange(of: store.pendingApprovals.count) { pin(proxy) }
                .onChange(of: store.pendingInputRequests.count) { pin(proxy) }
                .overlay(alignment: .bottom) {
                    if !follow && distanceFromBottom > Self.followSlack {
                        Button {
                            follow = true
                            withAnimation { proxy.scrollTo(Self.bottomId, anchor: .bottom) }
                        } label: {
                            Label("Latest", systemImage: "arrow.down")
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                        .padding(.bottom, 8)
                    }
                }
            }
            ComposerView(store: store, focused: $composerFocused)
                .padding(.horizontal, 24)
                .padding(.bottom, 16)
        }
    }

    private func pin(_ proxy: ScrollViewProxy) {
        if follow { proxy.scrollTo(Self.bottomId, anchor: .bottom) }
    }

    @ViewBuilder private var transcript: some View {
        if store.messages.isEmpty && store.pendingApprovals.isEmpty && store.pendingInputRequests.isEmpty {
            EmptyChatState {
                store.composerText = $0
                composerFocused = true
            }
        } else {
            LazyVStack(alignment: .leading, spacing: 20) {
                ForEach(turns) { turn in
                    switch turn.kind {
                    case .user(let message):
                        UserTurn(message: message)
                    case .tool(let message):
                        ToolEventRow(message: message)
                    case .assistant(let message, let tools):
                        AssistantTurn(
                            message: message,
                            tools: tools,
                            streamingSince: message.id == store.streamingMessageId
                                ? store.streamingStartedAt ?? Date() : nil
                        )
                    }
                }
                ForEach(store.pendingApprovals) { approval in
                    ApprovalCard(approval: approval) { approved in
                        store.decideApproval(approval.requestId, approved: approved)
                    }
                }
                ForEach(store.pendingInputRequests) { request in
                    InputRequestCard(request: request) { values in
                        store.resolveInputRequest(request.requestId, values: values)
                    }
                }
            }
        }
    }

    /// Group trailing tool lines into the assistant turn that owns them.
    private var turns: [Turn] {
        let messages = store.messages
        var result: [Turn] = []
        var index = 0
        while index < messages.count {
            let message = messages[index]
            switch message.role {
            case .tool:
                result.append(Turn(id: message.id, kind: .tool(message)))
                index += 1
            case .user:
                result.append(Turn(id: message.id, kind: .user(message)))
                index += 1
            case .assistant, .system:
                var end = index + 1
                while end < messages.count, messages[end].role == .tool { end += 1 }
                result.append(Turn(id: message.id, kind: .assistant(message, Array(messages[index + 1..<end]))))
                index = end
            }
        }
        return result
    }
}

/// Tracks distance from the bottom and breaks follow on a user scroll-up.
/// Scroll geometry needs macOS 15; on macOS 14 the transcript always follows.
private struct FollowTracking: ViewModifier {
    @Binding var follow: Bool
    @Binding var distanceFromBottom: CGFloat
    @Binding var userScrolling: Bool
    let slack: CGFloat

    func body(content: Content) -> some View {
        if #available(macOS 15.0, *) {
            content
                .defaultScrollAnchor(.bottom, for: .initialOffset)
                .onScrollPhaseChange { _, phase in
                    userScrolling = phase == .interacting || phase == .tracking || phase == .decelerating
                }
                .onScrollGeometryChange(for: CGFloat.self) { geometry in
                    geometry.contentSize.height - geometry.containerSize.height - geometry.contentOffset.y
                } action: { _, distance in
                    distanceFromBottom = distance
                    if distance <= slack {
                        follow = true
                    } else if userScrolling {
                        follow = false
                    }
                }
        } else {
            content.defaultScrollAnchor(.bottom)
        }
    }
}

private struct Turn: Identifiable {
    enum Kind {
        case user(ChatMessage)
        case tool(ChatMessage)
        case assistant(ChatMessage, [ChatMessage])
    }

    let id: String
    let kind: Kind
}

/// Empty transcript: what this surface is, and three ways to start.
private struct EmptyChatState: View {
    let pick: (String) -> Void

    private let starters = [
        ("Ask what RushDino can do", "sparkles"),
        ("Show the kanban board", "rectangle.split.3x1"),
        ("Schedule a daily standup summary at 9am", "calendar"),
    ]

    var body: some View {
        VStack(spacing: 12) {
            Text("Say hello.").font(.system(size: Theme.title, weight: .semibold))
            Text("RushDino runs entirely on this machine. Nothing you type leaves it.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.ash)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 420)
            HStack(spacing: 8) {
                ForEach(starters, id: \.0) { prompt, symbol in
                    Button { pick(prompt) } label: { Label(prompt, systemImage: symbol) }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                }
            }
        }
        .frame(maxWidth: .infinity, minHeight: 390)
    }
}

private struct UserTurn: View {
    let message: ChatMessage

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            Meta(text: message.createdAt.map { "you · \(shortTime($0))" } ?? "you")
            Text(message.content)
                .font(.system(size: Theme.body))
                .textSelection(.enabled)
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .card(fill: Theme.muted)
                .frame(maxWidth: 672, alignment: .trailing)
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
}

private struct AssistantTurn: View {
    let message: ChatMessage
    let tools: [ChatMessage]
    /// Non-nil while this turn is the live run.
    let streamingSince: Date?

    @State private var pulse = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            label
            HStack(alignment: .top, spacing: 12) {
                Capsule()
                    .fill(Theme.moss)
                    .frame(width: 2)
                    .opacity(streamingSince != nil ? (pulse ? 1 : 0.35) : 1)
                    .animation(
                        streamingSince != nil
                            ? .easeInOut(duration: 0.8).repeatForever(autoreverses: true) : .default,
                        value: pulse
                    )
                    .onAppear { pulse = streamingSince != nil }
                    .onChange(of: streamingSince == nil) { pulse = streamingSince != nil }
                if !message.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    MarkdownText(source: message.content)
                        .frame(maxWidth: 672, alignment: .leading)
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
    }

    @ViewBuilder private var label: some View {
        if let streamingSince {
            TimelineView(.periodic(from: streamingSince, by: 1)) { context in
                let seconds = max(0, Int(context.date.timeIntervalSince(streamingSince)))
                Meta(text: String(format: "rushdino · %d:%02d", seconds / 60, seconds % 60))
            }
        } else {
            Meta(text: message.createdAt.map { "rushdino · \(shortTime($0))" } ?? "rushdino")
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

/// RFC3339-ish timestamps collapse to HH:MM; anything else passes through.
func shortTime(_ timestamp: String) -> String {
    let chars = Array(timestamp)
    if chars.count >= 16, chars[4] == "-", chars[7] == "-", chars[10] == "T" || chars[10] == " " {
        return String(chars[11..<16])
    }
    return timestamp
}
