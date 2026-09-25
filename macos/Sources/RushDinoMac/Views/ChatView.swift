import RushDinoCore
import SwiftUI

/// Chat area: turn-structured transcript and composer. Pending approvals and
/// input requests live in the Decisions panel; the transcript only points there.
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
    /// Narrow side-panel mode: tighter gutters, and the decision notice
    /// navigates to the full chat screen (the Decisions panel only exists there).
    var compact = false
    @FocusState private var composerFocused: Bool
    @State private var follow = true
    @State private var distanceFromBottom: CGFloat = 0
    @State private var userScrolling = false

    /// How close to the bottom (pt) counts as "at the bottom".
    private static let followSlack: CGFloat = 32
    private static let bottomId = "transcript-bottom"

    private var isEmpty: Bool { store.messages.isEmpty }

    /// This chat is blocked on something in the Decisions panel.
    private var waitingOnDecision: Bool {
        !store.pendingApprovals.isEmpty || !store.pendingInputRequests.isEmpty
    }

    private var gutter: CGFloat { compact ? 16 : 40 }

    var body: some View {
        VStack(spacing: 0) {
            if isEmpty {
                // Outside the scroll view: nothing to scroll, so no scrollbar.
                EmptyChatState {
                    store.composerText = $0
                    composerFocused = true
                }
                .padding(.horizontal, gutter)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                messageScroll
            }
            ComposerView(store: store, focused: $composerFocused)
                .padding(.horizontal, gutter)
                .padding(.bottom, 20)
        }
        .enableHotReload()
    }

    private var messageScroll: some View {
        ScrollViewReader { proxy in
            ScrollView {
                transcript
                    .frame(maxWidth: Theme.column)
                    .padding(.horizontal, gutter)
                    .padding(.top, 28)
                    .padding(.bottom, 12)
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
    }

    private func pin(_ proxy: ScrollViewProxy) {
        if follow { proxy.scrollTo(Self.bottomId, anchor: .bottom) }
    }

    private var transcript: some View {
        let turns = turns
        let lastUser = store.messages.last { $0.role == .user }
        let idle = !store.isSending && !store.chatBusy
        return VStack(alignment: .leading, spacing: 24) {
            LazyVStack(alignment: .leading, spacing: 24) {
                ForEach(turns) { turn in
                    switch turn.kind {
                    case .user(let message):
                        UserTurn(
                            message: message,
                            edit: idle && message.id == lastUser?.id ? {
                                store.editInComposer(message.content)
                                composerFocused = true
                            } : nil
                        )
                    case .tool(let message):
                        ToolEventRow(message: message)
                    case .assistant(let message, let tools):
                        AssistantTurn(
                            message: message,
                            tools: tools,
                            streamingSince: message.id == store.streamingMessageId
                                ? store.streamingStartedAt ?? Date() : nil,
                            stopped: store.stoppedMessageIDs.contains(message.id),
                            askAgain: idle && turn.id == turns.last?.id
                                ? lastUser.map { user in { store.sendMessage(user.content) } } : nil
                        )
                    }
                }
            }
            if waitingOnDecision {
                DecisionNotice {
                    if compact {
                        store.loadDestination(.chat)
                    } else {
                        store.decisionsVisible = true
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

/// Inline pointer to the Decisions panel while this chat waits on the operator.
private struct DecisionNotice: View {
    let show: () -> Void

    var body: some View {
        Button(action: show) {
            HStack(spacing: 8) {
                Image(systemName: "hand.raised.fill").foregroundStyle(Theme.amber)
                Text("Waiting for your decision")
                    .foregroundStyle(Theme.bone)
                Text("Open Decisions →").foregroundStyle(Theme.ash)
            }
            .font(.system(size: Theme.secondary))
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .card(fill: Theme.gateSurface)
        }
        .buttonStyle(.plain)
    }
}

/// Tracks distance from the bottom and breaks follow on a user scroll-up.
private struct FollowTracking: ViewModifier {
    @Binding var follow: Bool
    @Binding var distanceFromBottom: CGFloat
    @Binding var userScrolling: Bool
    let slack: CGFloat

    func body(content: Content) -> some View {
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

/// Empty transcript: a time-of-day greeting, a question, and a few starters
/// drawn from a pool so the screen does not read the same every time.
private struct EmptyChatState: View {
    let pick: (String) -> Void
    @State private var starters = Array(Self.pool.shuffled().prefix(3))

    private static let pool: [(String, String)] = [
        ("What can you do on this machine?", "sparkles"),
        ("Plan a multi-step workflow for me", "arrow.triangle.branch"),
        ("Schedule a daily standup summary at 9am", "calendar"),
        ("Summarize what my agents did today", "list.bullet.rectangle"),
        ("Search the web and brief me on a topic", "magnifyingglass"),
        ("Help me draft a message to my team", "text.bubble"),
    ]

    private var greeting: String {
        switch Calendar.current.component(.hour, from: Date()) {
        case 5..<12: "Good morning."
        case 12..<18: "Good afternoon."
        default: "Good evening."
        }
    }

    var body: some View {
        VStack(spacing: 24) {
            VStack(spacing: 8) {
                Text(greeting)
                    .font(.system(size: Theme.title + 6, weight: .semibold))
                Text("What can I help you with today?")
                    .font(.system(size: Theme.body))
                    .foregroundStyle(Theme.bone.opacity(0.85))
                Text("Pick a suggestion or type below. Messages go only to the model provider you choose in Settings.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.ash)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 440)
                    .padding(.top, 2)
            }
            VStack(spacing: 8) {
                ForEach(starters, id: \.0) { prompt, symbol in
                    StarterCard(prompt: prompt, symbol: symbol) { pick(prompt) }
                }
            }
            .frame(maxWidth: 420)
            Button {
                withAnimation(.easeInOut(duration: 0.2)) {
                    starters = Array(Self.pool.filter { item in !starters.contains { $0.0 == item.0 } }
                        .shuffled().prefix(3))
                }
            } label: {
                Label("More ideas", systemImage: "arrow.triangle.2.circlepath")
                    .font(.system(size: Theme.micro))
            }
            .buttonStyle(.borderless)
            .foregroundStyle(Theme.ash)
        }
        .frame(maxWidth: .infinity)
    }
}

/// One starter prompt; picking it fills the composer rather than sending.
private struct StarterCard: View {
    let prompt: String
    let symbol: String
    let pick: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: pick) {
            HStack(spacing: 10) {
                Image(systemName: symbol)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.moss)
                    .frame(width: 16)
                Text(prompt)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.bone)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Image(systemName: "arrow.up.left")
                    .font(.system(size: 10, weight: .medium))
                    .foregroundStyle(Theme.ash)
                    .opacity(hovering ? 1 : 0)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .card(fill: hovering ? Theme.ridge : Theme.muted)
            .contentShape(RoundedRectangle(cornerRadius: 6))
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
    }
}
