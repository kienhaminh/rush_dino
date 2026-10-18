import RushDinoCore
import SwiftUI

/// Chat area: the transcript and the composer. The agent's questions are cards at the end of the
/// transcript.
///
/// Operator messages sit in tinted bubbles on the right; agent replies use the reading column.
/// A live run is a single status bubble.
struct ChatView: View {
    @Bindable var store: AppStore
    var focused: FocusState<WorkspaceInput?>.Binding

    private var gutter: CGFloat { 24 }

    var body: some View {
        VStack(spacing: 0) {
            ChatTranscriptView(store: store) { focused.wrappedValue = .composer }
            ComposerView(store: store, focused: focused)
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
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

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
            if store.needsProviderConnection {
                VStack(spacing: 14) {
                    MascotAvatar(size: compact ? 56 : 88)
                    Text(AppStore.executionOfflineMessage)
                        .font(.system(size: compact ? Theme.headline : Theme.title + 2, weight: .semibold))
                    Button("Connect provider") { store.openSettings(.providers) }
                        .buttonStyle(.primary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                EmptyChatState(compact: compact) {
                    store.composerText = $0
                    focusComposer()
                }
                .padding(.horizontal, gutter)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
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
                    .padding(.top, compact ? 12 : 16)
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
            .onChange(of: store.waitingQuestions.count) { pin(proxy) }
            .onChange(of: store.answeredQuestions.count) { pin(proxy) }
            .onChange(of: store.isSending) { pin(proxy) }
            .overlay(alignment: .bottom) {
                if !follow && !nearBottom {
                    Button {
                        follow = true
                        withAnimation(controlMotion(reduceMotion, 0.2)) { proxy.scrollTo(Self.bottomId, anchor: .bottom) }
                    } label: {
                        Label("Latest", systemImage: "arrow.down")
                    }
                    .controlSize(.small)
                    .padding(.bottom, 8)
                }
            }
        }
    }

    /// A finished reply in the open conversation can be reported seen and rated; one still streaming cannot.
    private func replyFeedback(for agent: AgentTurn) -> ReplyFeedback? {
        let conversationID = store.selectedConversationID
        guard let messageID = agent.replyMessageID,
              store.streamingMessageId.map(agent.messageIDs.contains) != true
        else { return nil }
        return ReplyFeedback(
            messageID: messageID,
            rating: store.responseFeedback.ratings[messageID],
            seen: { store.reportResponseSeen(conversationID: conversationID, messageID: messageID) },
            rate: { rating, correction in
                store.rateResponse(
                    conversationID: conversationID, messageID: messageID, rating: rating, correction: correction
                )
            }
        )
    }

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
                            store: store,
                            conversationID: store.selectedConversationID,
                            streamingSince: streamingID.map(agent.messageIDs.contains) == true
                                ? store.streamingStartedAt ?? Date() : nil,
                            stopped: agent.messageIDs.contains(where: store.stoppedMessageIDs.contains),
                            askAgain: !live && turn.id == turns.last?.id
                                ? lastUser.map { user in { store.sendMessage(user.content, projectID: user.projectId) } } : nil,
                            openTrace: agent.traceId == nil ? nil : { store.openTrace(for: agent) },
                            feedback: replyFeedback(for: agent)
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
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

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
                    Text("Pick a suggestion or choose a provider and model in the composer.")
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
                withAnimation(controlMotion(reduceMotion, 0.2)) {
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
    @FocusState private var focused: Bool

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
        .focused($focused)
        .focusRing(focused, radius: Theme.Radius.md)
        .onHover { hovering = $0 }
    }
}
