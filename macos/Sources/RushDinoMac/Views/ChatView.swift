import AppKit
import RushDinoCore
import SwiftUI

struct ChatView: View {
    @Bindable var store: AppStore
    var compact = false
    var floating = false
    var visible = true
    @FocusState private var composerFocused: Bool
    @State private var follow = true
    @State private var nearBottom = true
    @State private var userScrolling = false
    @State private var measuredScrollerWidth: CGFloat = 0

    /// How close to the bottom (pt) counts as "at the bottom".
    private static let followSlack: CGFloat = 32
    private static let bottomId = "transcript-bottom"

    private var isEmpty: Bool { store.messages.isEmpty && store.chatFailure == nil }

    private var gutter: CGFloat { 16 }

    private var scrollerWidth: CGFloat {
        isEmpty ? 0 : measuredScrollerWidth
    }

    var body: some View {
        VStack(spacing: 0) {
            Group {
                if isEmpty && store.historyLoading {
                    DinoLoader(label: "Loading conversation…")
                } else if isEmpty && store.decisionCount == 0 {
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
            }
            .frame(height: floating && !store.floatingChatExpanded ? 0 : nil)
            .frame(maxHeight: floating && !store.floatingChatExpanded ? 0 : .infinity)
            .clipped()
            .allowsHitTesting(!floating || store.floatingChatExpanded)
            .accessibilityHidden(floating && !store.floatingChatExpanded)
            ComposerView(store: store, focused: $composerFocused, floating: floating, compact: compact)
                .padding(.horizontal, floating ? 0 : gutter)
                .padding(.trailing, floating ? 0 : scrollerWidth)
                .padding(.bottom, floating ? 0 : 16)
        }
        .disabled(!visible)
        .onChange(of: visible, initial: true) { _, visible in
            composerFocused = visible && (!floating || store.floatingChatExpanded)
        }
        .onChange(of: floating) { _, floating in
            composerFocused = visible && (!floating || store.floatingChatExpanded)
        }
        .onChange(of: store.floatingChatExpanded) { _, expanded in
            guard floating else { return }
            composerFocused = visible && expanded
        }
        .onChange(of: statusAnnouncement) { _, announcement in
            guard visible else { return }
            NSAccessibility.post(element: NSApplication.shared, notification: .announcementRequested, userInfo: [
                .announcement: announcement, .priority: NSAccessibilityPriorityLevel.medium.rawValue,
            ])
        }
        .enableHotReload()
    }

    private var messageScroll: some View {
        GeometryReader { geometry in
            let availableWidth = max(0, min(geometry.size.width, Theme.column) - gutter * 2 - scrollerWidth)
            ScrollViewReader { proxy in
                ScrollView {
                    transcript(maxBubbleWidth: availableWidth)
                        .frame(maxWidth: Theme.column)
                    .padding(.horizontal, gutter)
                        .padding(.top, 20)
                        .padding(.bottom, 30)
                        .frame(maxWidth: .infinity)
                    Color.clear.frame(height: 1).id(Self.bottomId)
                }
                .mask {
                    VStack(spacing: 0) {
                        Rectangle()
                        LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom)
                            .frame(height: 22)
                    }
                }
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
                .onChange(of: store.decisionCount) { pin(proxy) }
                .onChange(of: store.isSending) { pin(proxy) }
                .overlay(alignment: .bottom) {
                    if !follow && !nearBottom {
                        Button {
                            follow = true
                            withAnimation { proxy.scrollTo(Self.bottomId, anchor: .bottom) }
                        } label: {
                            Label("Latest", icon: .down)
                        }
                        .controlSize(.small)
                        .padding(.bottom, 8)
                    }
                }
            }
        }
    }

    private func pin(_ proxy: ScrollViewProxy) {
        if follow { proxy.scrollTo(Self.bottomId, anchor: .bottom) }
    }

    private func transcript(maxBubbleWidth: CGFloat) -> some View {
        let turns = ChatTranscript.turns(store.messages)
        let unanswered = ChatTranscript.unansweredTraces(turns)
        let idle = !store.isSending && !store.chatBusy
        return VStack(alignment: .leading, spacing: 0) {
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(Array(turns.enumerated()), id: \.element.id) { index, turn in
                    VStack(alignment: .leading, spacing: 0) {
                        let priorUser = precedingUser(for: index, in: turns)
                        let day = turnDate(turn)
                        if let day, index == 0 || turnDate(turns[index - 1]).map({ !Calendar.current.isDate($0, inSameDayAs: day) }) != false {
                            Text(dayLabel(day))
                                .font(.system(size: Theme.secondary))
                                .foregroundStyle(Theme.textMuted)
                                .frame(maxWidth: .infinity)
                                .padding(.top, index == 0 ? 0 : 22)
                                .padding(.bottom, 18)
                        }
                        Group {
                            switch turn {
                            case .user(let message):
                                UserTurn(
                                    message: message,
                                    maxBubbleWidth: min(480, maxBubbleWidth * 0.74),
                                    edit: idle ? {
                                        store.editInComposer(message.content, projectID: message.projectId)
                                        composerFocused = true
                                    } : nil,
                                    openTrace: unanswered[message.id].map { id in { store.openTurnTrace(id) } }
                                )
                                if index + 1 == turns.count || isUser(turns[index + 1]) {
                                    unansweredOutcome(message)
                                        .padding(.top, 8)
                                }
                            case .agent(let agent):
                                if !(store.isSending && store.streamingMessageId.map(agent.messageIDs.contains) == true) {
                                    if let traceID = agent.traceId, let run = store.chatRunsByTrace[traceID], run.state == "failed" {
                                        ChatFailureNotice(failure: ChatFailure(
                                            message: run.error ?? "The run could not finish.", prompt: priorUser?.content ?? "",
                                            projectID: priorUser?.projectId, partialReply: run.outputText ?? agent.text
                                        ), retry: {
                                            if let priorUser { store.sendMessage(priorUser.content, projectID: priorUser.projectId) }
                                        }, openTrace: { store.openTurnTrace(traceID) },
                                           canRetry: idle && priorUser != nil)
                                    } else {
                                    AgentTurnView(
                                        turn: agent,
                                        streamingSince: nil,
                                        stopped: agent.messageIDs.contains(where: store.stoppedMessageIDs.contains)
                                            || agent.traceId.flatMap { store.chatRunsByTrace[$0]?.state } == "aborted",
                                        askAgain: idle
                                            ? priorUser.map { user in { store.sendMessage(user.content, projectID: user.projectId) } } : nil,
                                        openTrace: { store.openTrace(for: agent) },
                                        finalOnly: true,
                                        maxBubbleWidth: min(540, maxBubbleWidth * 0.8)
                                    )
                                    }
                                }
                            }
                        }
                        .padding(.top, index == 0 ? 0 : turnSpacing(from: turns[index - 1], to: turn))
                    }
                }
            }

            if store.isSending && !waitingOnThisChat {
                ChatWorkingStatus(
                    steps: turns.compactMap { turn -> [ToolStep]? in
                        guard case .agent(let agent) = turn,
                              store.streamingMessageId.map(agent.messageIDs.contains) == true else { return nil }
                        return agent.steps
                    }.last ?? [],
                    since: store.streamingStartedAt ?? Date(),
                    stopping: store.stoppingRunID != nil
                )
                .padding(.top, 6)
            }
            if let failure = store.chatFailure {
                ChatFailureNotice(failure: failure, retry: {
                    store.sendMessage(failure.prompt, projectID: failure.projectID)
                }, openTrace: { store.openTurnTrace(nil) }, canRetry: idle)
                .padding(.top, 8)
            }
            if store.decisionCount > 0 {
                pendingDecisions(maxWidth: min(540, maxBubbleWidth * 0.8))
                    .padding(.top, 16)
            }

        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func turnDate(_ turn: TranscriptTurn) -> Date? {
        let timestamp: String?
        switch turn {
        case .user(let message): timestamp = message.createdAt
        case .agent(let agent): timestamp = agent.repliedAt
        }
        guard let timestamp else { return nil }
        return Self.timestampParser.date(from: timestamp)
            ?? Self.fractionalTimestampParser.date(from: timestamp)
    }

    private static let timestampParser = ISO8601DateFormatter()
    private static let fractionalTimestampParser: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()

    private func isUser(_ turn: TranscriptTurn) -> Bool {
        if case .user = turn { return true }
        return false
    }

    @ViewBuilder private func unansweredOutcome(_ message: ChatMessage) -> some View {
        if let traceID = message.traceId, let run = store.chatRunsByTrace[traceID] {
            if run.state == "failed" {
                ChatFailureNotice(failure: ChatFailure(
                    message: run.error ?? "The run could not finish.", prompt: message.content,
                    projectID: message.projectId, partialReply: run.outputText ?? ""
                ), retry: { store.sendMessage(message.content, projectID: message.projectId) },
                   openTrace: { store.openTurnTrace(traceID) }, canRetry: !store.isSending && !store.chatBusy)
            } else if run.state == "aborted" {
                VStack(alignment: .leading, spacing: 8) {
                    if let output = run.outputText, !output.isEmpty { MarkdownText(source: output) }
                    HStack(spacing: 8) {
                        Meta(text: "Stopped")
                        Button("Open trace") { store.openTurnTrace(traceID) }
                            .buttonStyle(.textLink).controlSize(.small)
                    }
                }
                .padding(15)
                .background(Theme.fill, in: UnevenRoundedRectangle(cornerRadii: .init(
                    topLeading: 12, bottomLeading: 4, bottomTrailing: 12, topTrailing: 12
                )))
                .accessibilityLabel("RushDino: Stopped")
            }
        }
    }

    private func dayLabel(_ day: Date) -> String {
        if Calendar.current.isDateInToday(day) { return "Today" }
        if Calendar.current.isDateInYesterday(day) { return "Yesterday" }
        return day.formatted(date: .abbreviated, time: .omitted)
    }

    private func turnSpacing(from previous: TranscriptTurn, to current: TranscriptTurn) -> CGFloat {
        if case .user = previous, case .agent = current { return 8 }
        return 22
    }

    private func precedingUser(for index: Int, in turns: [TranscriptTurn]) -> ChatMessage? {
        guard index > 0, case .user(let message) = turns[index - 1] else { return nil }
        return message
    }

    private func pendingDecisions(maxWidth: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            ForEach(store.commandApprovals) { approval in
                PendingDecisionNotice(
                    title: approval.kind == "scope" ? "Scope request" : "Command request",
                    subtitle: decisionSummary(approval.conversationId, detail: [approval.commandId, approval.commandLine].compactMap { $0 }.joined(separator: " · ")),
                    maxWidth: maxWidth, show: store.showDecisions
                )
            }
            ForEach(store.decisionApprovals) { approval in
                PendingDecisionNotice(
                    title: approval.tool == "exec.process" ? "Command request" : "Tool request",
                    subtitle: decisionSummary(approval.conversationId, detail: toolDecisionDetail(approval)),
                    maxWidth: maxWidth, show: store.showDecisions
                )
            }
            ForEach(store.decisionInputRequests) { request in
                PendingDecisionNotice(
                    title: "Input requested",
                    subtitle: decisionSummary(request.conversationId, detail: request.spec.title),
                    maxWidth: maxWidth, show: store.showDecisions
                )
            }
        }
    }

    private func decisionSummary(_ conversationID: String?, detail: String) -> String {
        let source = store.decisionSource(conversationID)
        return source == "This chat" ? detail : "\(source) · \(detail)"
    }

    private func toolDecisionDetail(_ approval: DecisionApproval) -> String {
        let keys = ["command", "cmd", "path", "file_path", "query", "url", "pattern", "name"]
        let detail = keys.compactMap { approval.arguments[$0]?.stringValue }.first
        return [approval.tool, detail].compactMap { $0 }.joined(separator: " · ")
    }

    private var waitingOnThisChat: Bool {
        !store.pendingApprovals.isEmpty || !store.pendingInputRequests.isEmpty
            || store.decisionApprovals.contains { $0.conversationId == store.selectedConversationID }
            || store.decisionInputRequests.contains { $0.conversationId == store.selectedConversationID }
            || store.commandApprovals.contains { $0.conversationId == store.selectedConversationID }
    }

    private var statusAnnouncement: String {
        if store.stoppingRunID != nil { return "RushDino is stopping" }
        if store.chatFailure != nil { return "The reply stopped" }
        if waitingOnThisChat { return "RushDino needs your decision" }
        if store.isSending { return "RushDino is working" }
        return "RushDino finished the turn"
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
            .defaultScrollAnchor(.bottom, for: .alignment)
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

    private static let pool: [(String, AppIcon.Name)] = [
        ("What can you do on this machine?", .sparkle),
        ("Draft a multi-step plan for me", .plans),
        ("Schedule a daily standup summary at 9am", .calendar),
        ("Summarize what my agents did today", .list),
        ("Search the web and brief me on a topic", .search),
        ("Help me draft a message to my team", .chat),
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
                Label("More ideas", icon: .refresh)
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
    let symbol: AppIcon.Name
    let pick: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: pick) {
            HStack(spacing: 10) {
                AppIcon(symbol, size: 12)
                    .foregroundStyle(Theme.accent)
                    .frame(width: 16)
                Text(prompt)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                Spacer(minLength: 0)
                AppIcon(.arrowNW, size: 10)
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
