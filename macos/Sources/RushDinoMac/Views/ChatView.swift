import RushDinoCore
import SwiftUI

/// Chat area: turn-structured transcript and composer. Pending approvals and
/// input requests live in the Decisions panel; the transcript only points there.
///
/// Operator messages sit in right-aligned cards; each agent reply is plain
/// prose with its tool calls folded into "N steps" lines.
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
    @State private var nearBottom = true
    @State private var userScrolling = false
    @State private var measuredScrollerWidth: CGFloat = 0

    /// How close to the bottom (pt) counts as "at the bottom".
    private static let followSlack: CGFloat = 32
    private static let bottomId = "transcript-bottom"

    private var isEmpty: Bool { store.messages.isEmpty }

    /// This chat is blocked on something in the Decisions panel.
    private var waitingOnDecision: Bool {
        !store.pendingApprovals.isEmpty || !store.pendingInputRequests.isEmpty
    }

    private var gutter: CGFloat { compact ? 16 : 40 }

    private var scrollerWidth: CGFloat {
        isEmpty ? 0 : measuredScrollerWidth
    }

    var body: some View {
        VStack(spacing: 0) {
            if isEmpty && store.historyLoading {
                DinoLoader(label: "Loading conversation…")
            } else if isEmpty {
                // Outside the scroll view: nothing to scroll, so no scrollbar.
                EmptyChatState(compact: compact) {
                    store.composerText = $0
                    composerFocused = true
                }
                .padding(.horizontal, gutter)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                messageScroll
            }
            if store.conversationPendingChanges {
                PendingChangesNotice(applying: store.epochRefreshPending) {
                    Task { await store.applyPendingChanges() }
                }
                .frame(maxWidth: Theme.column)
                .padding(.horizontal, gutter)
                .padding(.trailing, scrollerWidth)
                .padding(.bottom, 8)
            }
            ComposerView(store: store, focused: $composerFocused, compact: compact)
                .padding(.horizontal, gutter)
                .padding(.trailing, scrollerWidth)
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
            .clipped()
            .onScrollGeometryChange(for: CGFloat.self) { geometry in
                max((geometry.containerSize.width - geometry.contentSize.width).rounded(), 0)
            } action: { _, width in
                measuredScrollerWidth = width
            }
            .modifier(FollowTracking(
                follow: $follow,
                nearBottom: $nearBottom,
                userScrolling: $userScrolling,
                slack: Self.followSlack
            ))
            .task {
                for delay in [0, 80, 250] {
                    try? await Task.sleep(for: .milliseconds(delay))
                    pin(proxy)
                }
            }
            .onChange(of: store.messages) { pin(proxy) }
            .onChange(of: store.pendingApprovals.count) { pin(proxy) }
            .onChange(of: store.pendingInputRequests.count) { pin(proxy) }
            .overlay(alignment: .bottom) {
                if !follow && !nearBottom {
                    Button {
                        follow = true
                        withAnimation { proxy.scrollTo(Self.bottomId, anchor: .bottom) }
                    } label: {
                        Label("Latest", systemImage: "arrow.down")
                    }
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
        let turns = ChatTranscript.turns(store.messages)
        let unanswered = ChatTranscript.unansweredTraces(turns)
        let lastUser = store.messages.last { $0.role == .user }
        let idle = !store.isSending && !store.chatBusy
        return VStack(alignment: .leading, spacing: 28) {
            LazyVStack(alignment: .leading, spacing: 28) {
                ForEach(turns) { turn in
                    switch turn {
                    case .user(let message):
                        UserTurn(
                            message: message,
                            edit: idle && message.id == lastUser?.id ? {
                                store.editInComposer(message.content, projectID: message.projectId)
                                composerFocused = true
                            } : nil,
                            openTrace: unanswered[message.id].map { id in { store.openTurnTrace(id) } }
                        )
                    case .agent(let agent):
                        AgentTurnView(
                            turn: agent,
                            streamingSince: store.streamingMessageId.map(agent.messageIDs.contains) == true
                                ? store.streamingStartedAt ?? Date() : nil,
                            stopped: agent.messageIDs.contains(where: store.stoppedMessageIDs.contains),
                            askAgain: idle && turn.id == turns.last?.id
                                ? lastUser.map { user in { store.sendMessage(user.content, projectID: user.projectId) } } : nil,
                            openTrace: agent.traceId == nil ? nil : { store.openTrace(for: agent) },
                            inspectTask: { task, execution in
                                store.openTaskActivity(taskID: task, executionID: execution)
                            }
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
}

/// Inline pointer to the Decisions panel while this chat waits on the operator.
private struct DecisionNotice: View {
    let show: () -> Void

    var body: some View {
        Button(action: show) {
            HStack(spacing: 8) {
                Image(systemName: "hand.raised.fill").foregroundStyle(Theme.attention)
                Text("Waiting for your decision")
                    .foregroundStyle(Theme.text)
                Text("Open Decisions →").foregroundStyle(Theme.textMuted)
            }
            .font(.system(size: Theme.secondary))
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .card(fill: Theme.attentionSurface)
        }
        .buttonStyle(.plain)
    }
}

/// Skills, memory, agents, or tools changed since this chat's Epoch was bound.
private struct PendingChangesNotice: View {
    let applying: Bool
    let apply: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Circle().fill(Theme.attentionFill).frame(width: 6, height: 6)
            Text("Pending changes apply at the next boundary")
                .foregroundStyle(Theme.text)
            Spacer(minLength: 8)
            Button("Apply changes now", action: apply)
                .controlSize(.small)
                .disabled(applying)
        }
        .font(.system(size: Theme.secondary))
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .card(fill: Theme.attentionSurface)
        .help("Skills, memory, agents, preferences, or tools changed. Applying now rebuilds this chat's prompt; the next turn misses the prompt cache once.")
    }
}

/// Tracks whether the transcript sits at the bottom and breaks follow on a user scroll-up.
private struct FollowTracking: ViewModifier {
    @Binding var follow: Bool
    @Binding var nearBottom: Bool
    @Binding var userScrolling: Bool
    let slack: CGFloat

    func body(content: Content) -> some View {
        content
            .defaultScrollAnchor(.bottom, for: .initialOffset)
            .onScrollPhaseChange { _, phase in
                userScrolling = phase == .interacting || phase == .tracking || phase == .decelerating
                if phase == .interacting && !nearBottom { follow = false }
            }
            .onScrollGeometryChange(for: Bool.self) { geometry in
                geometry.contentSize.height - geometry.visibleRect.maxY <= slack
            } action: { _, near in
                nearBottom = near
                if near {
                    follow = true
                } else if userScrolling {
                    follow = false
                }
            }
    }
}

/// Empty transcript: a time-of-day greeting, a question, and a few starters
/// drawn from a pool so the screen does not read the same every time.
private struct EmptyChatState: View {
    var compact = false
    let pick: (String) -> Void
    @State private var starters = Array(Self.pool.shuffled().prefix(3))

    private static let pool: [(String, String)] = [
        ("What can you do on this machine?", "sparkles"),
        ("Draft a multi-step plan for me", "arrow.triangle.branch"),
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
        VStack(spacing: compact ? 16 : 24) {
            VStack(spacing: compact ? 4 : 8) {
                Text(greeting)
                    .font(.system(size: compact ? Theme.headline : Theme.title + 6, weight: .semibold))
                Text("What can I help you with today?")
                    .font(.system(size: compact ? Theme.secondary : Theme.body))
                    .foregroundStyle(Theme.text)
                if !compact {
                    Text("Pick a suggestion or type below. Messages go only to the model provider you choose in Settings.")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: 440)
                        .padding(.top, 2)
                }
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
            .buttonStyle(.ghost)
            .foregroundStyle(Theme.textMuted)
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
                    .foregroundStyle(Theme.accent)
                    .frame(width: 16)
                Text(prompt)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Image(systemName: "arrow.up.left")
                    .font(.system(size: 10, weight: .medium))
                    .foregroundStyle(Theme.textMuted)
                    .opacity(hovering ? 1 : 0)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .card(fill: hovering ? Theme.selection : Theme.fill)
            .contentShape(RoundedRectangle(cornerRadius: Theme.Radius.sm))
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
    }
}
