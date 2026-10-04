import RushDinoCore
import SwiftUI

/// Chat area: the transcript and the composer. Pending approvals and the agent's questions
/// are cards at the end of the transcript.
///
/// Operator messages sit in tinted bubbles on the right, each finished agent reply in a grey
/// bubble on the left; a live run is a single status bubble.
struct ChatView: View {
    @Bindable var store: AppStore
    @FocusState private var composerFocused: Bool

    private var gutter: CGFloat { 24 }

    var body: some View {
        VStack(spacing: 0) {
            ChatTranscriptView(store: store) { composerFocused = true }
            if store.conversationPendingChanges {
                PendingChangesNotice(applying: store.epochRefreshPending) {
                    Task { await store.applyPendingChanges() }
                }
                .frame(maxWidth: Theme.column)
                .padding(.horizontal, gutter)
                .padding(.bottom, 8)
            }
            ComposerView(store: store, focused: $composerFocused)
                .padding(.horizontal, gutter)
                .padding(.bottom, 16)
        }
        .enableHotReload()
    }
}

/// The scrolling transcript. It follows new content like `tail -f`: scrolling up breaks follow,
/// and returning to the bottom (or the "Latest" chip) restores it.
struct ChatTranscriptView: View {
    @Bindable var store: AppStore
    var compact = false
    let focusComposer: () -> Void
    @State private var follow = true
    @State private var nearBottom = true
    @State private var userScrolling = false

    /// How close to the bottom (pt) counts as "at the bottom".
    private static let followSlack: CGFloat = 32
    private static let bottomId = "transcript-bottom"

    private var isEmpty: Bool { store.messages.isEmpty }

    private var gutter: CGFloat { compact ? 16 : 24 }

    var body: some View {
        if isEmpty && store.historyLoading {
            DinoLoader(label: "Loading conversation…")
        } else if isEmpty {
            // Outside the scroll view: nothing to scroll, so no scrollbar.
            EmptyChatState(compact: compact) {
                store.composerText = $0
                focusComposer()
            }
            .padding(.horizontal, gutter)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            messageScroll
        }
    }

    private var messageScroll: some View {
        ScrollViewReader { proxy in
            ScrollView {
                transcript
                    .frame(maxWidth: Theme.column)
                    .padding(.horizontal, gutter)
                    .padding(.top, mascotHeaderHeight)
                    .padding(.bottom, 30)
                    .frame(maxWidth: .infinity)
                Color.clear.frame(height: 1).id(Self.bottomId)
            }
            .scrollIndicators(.never)
            .clipped()
            .mask {
                VStack(spacing: 0) {
                    LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom).frame(height: 14)
                    Rectangle()
                    LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom).frame(height: 22)
                }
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
            .onChange(of: store.decisionCount) { pin(proxy) }
            .onChange(of: store.answeredQuestions.count) { pin(proxy) }
            .onChange(of: store.isSending) { pin(proxy) }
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
            .overlay(alignment: .top) {
                ZStack(alignment: .top) {
                    Rectangle()
                        .fill(.ultraThinMaterial)
                        .mask(
                            LinearGradient(
                                colors: [.black, Color.black.opacity(0.3), .clear],
                                startPoint: .top,
                                endPoint: .bottom
                            )
                        )
                    LinearGradient(
                        colors: [
                            Theme.canvas.opacity(0.75),
                            Theme.canvas.opacity(0.2),
                            Color.clear,
                        ],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                }
                .frame(height: 16)
                .allowsHitTesting(false)
            }
        }
    }

    private var mascotHeaderHeight: CGFloat { compact ? 34 : 54 }

    private func pin(_ proxy: ScrollViewProxy) {
        if follow { proxy.scrollTo(Self.bottomId, anchor: .bottom) }
    }

    private var transcript: some View {
        let turns = ChatTranscript.turns(store.messages)
        let unanswered = ChatTranscript.unansweredTraces(turns)
        let lastUser = store.messages.last { $0.role == .user }
        let live = store.isSending || store.chatBusy
        let streamingID = store.streamingMessageId
        let answered = store.answeredQuestions.filter {
            $0.conversationId == nil || $0.conversationId == store.selectedConversationID
        }
        let anchored = Set(turns.flatMap(\.messageIDs))
        let hasLiveTurn = turns.contains { turn in
            if case .agent(let agent) = turn, let streamingID { return agent.messageIDs.contains(streamingID) }
            return false
        }
        return VStack(alignment: .leading, spacing: 8) {
            if let day = store.messages.first?.createdAt.flatMap(dayLabel) {
                Text(day)
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(Theme.textSubtle)
                    .frame(maxWidth: .infinity)
                    .padding(.bottom, 6)
            }
            LazyVStack(alignment: .leading, spacing: 8) {
                ForEach(Array(turns.enumerated()), id: \.element.id) { index, turn in
                    switch turn {
                    case .user(let message):
                        UserTurn(
                            message: message,
                            edit: !live && message.id == lastUser?.id ? {
                                store.editInComposer(message.content, projectID: message.projectId)
                                focusComposer()
                            } : nil
                        )
                        .padding(.top, index > 0 ? 6 : 0)
                        if !live, let traceId = unanswered[message.id] {
                            FailureBubble(
                                retry: message.id == lastUser?.id ? {
                                    store.sendMessage(message.content, projectID: message.projectId)
                                } : nil,
                                openTrace: { store.openTurnTrace(traceId) }
                            )
                        }
                    case .agent(let agent):
                        AgentTurnView(
                            turn: agent,
                            streamingSince: streamingID.map(agent.messageIDs.contains) == true
                                ? store.streamingStartedAt ?? Date() : nil,
                            stopped: agent.messageIDs.contains(where: store.stoppedMessageIDs.contains),
                            askAgain: !live && turn.id == turns.last?.id
                                ? lastUser.map { user in { store.sendMessage(user.content, projectID: user.projectId) } } : nil,
                            openTrace: agent.traceId == nil ? nil : { store.openTrace(for: agent) }
                        )
                    }
                    ForEach(answered.filter { question in
                        question.afterMessageID.map(turn.messageIDs.contains) == true
                    }) { AnsweredQuestionLine(question: $0) }
                }
                if live && !hasLiveTurn {
                    WorkingBubble(steps: [], since: store.streamingStartedAt ?? Date())
                }
                ForEach(answered.filter { question in
                    question.afterMessageID.map { !anchored.contains($0) } ?? true
                }) { AnsweredQuestionLine(question: $0) }
                PendingRequests(store: store)
            }
        }
    }
}

private extension TranscriptTurn {
    var messageIDs: [String] {
        switch self {
        case .user(let message): [message.id]
        case .agent(let turn): turn.messageIDs
        }
    }
}

/// The mascot and its name, pinned above the transcript.
struct ChatMascotBadge: View {
    var compact = false

    var body: some View {
        VStack(spacing: 2) {
            MascotAvatar(size: compact ? 44 : 56)
                .shadow(color: .black.opacity(0.22), radius: 5, y: 2)
            Text(Mascot.name)
                .font(.system(size: 12, weight: .bold))
                .foregroundStyle(Theme.text)
                .padding(.horizontal, 10)
                .frame(height: 22)
                .background(Theme.surface, in: Capsule())
                .overlay(Capsule().strokeBorder(Theme.border))
                .shadow(color: .black.opacity(0.08), radius: 6, y: 2)
        }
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
                MascotAvatar(size: compact ? 56 : 88)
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
