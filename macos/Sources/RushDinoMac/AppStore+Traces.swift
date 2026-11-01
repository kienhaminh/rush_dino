import Foundation
import Observation
import RushDinoCore

/// What the trace panel opens on: a trace, the span to select, and the
/// scope its recent-traces list starts filtered to.
struct TraceTarget: Identifiable {
    let id = UUID()
    var traceID: String?
    var focusSpanID: String?
    var scope: TraceQuery
}

extension AppStore {
    func openToolTrace(_ traceID: String, spanID: String?) {
        traceTarget = TraceTarget(traceID: traceID, focusSpanID: spanID, scope: TraceQuery())
    }

    func openTrace(for turn: AgentTurn) {
        openTurnTrace(turn.traceId)
    }

    func openTurnTrace(_ traceID: String?) {
        traceTarget = TraceTarget(
            traceID: traceID,
            scope: TraceQuery(conversationId: selectedConversationID)
        )
    }

    func openTrace(for attempt: WorkflowAttempt, workflowID: String) {
        traceTarget = TraceTarget(
            traceID: attempt.traceId,
            focusSpanID: attempt.attemptId,
            scope: TraceQuery(workflowId: workflowID)
        )
    }

    /// Copies the server's last turn trace id onto the local messages after the last user message.
    func adoptLatestTraceID(from serverMessages: [ChatMessage]) {
        guard case .agent(let turn)? = ChatTranscript.turns(serverMessages).last,
              let traceID = turn.traceId,
              serverMessages.count(where: { $0.role == .user }) == messages.count(where: { $0.role == .user }),
              let lastUser = messages.lastIndex(where: { $0.role == .user }) else { return }
        for index in messages.indices where index > lastUser && messages[index].traceId == nil {
            messages[index].traceId = traceID
        }
    }

    /// Polls until the stopped turn's trace id is persisted, for up to 3 s.
    func adoptStoppedTurnTraceID() async {
        for _ in 0..<10 {
            guard let last = messages.last, last.role != .user, last.traceId == nil else { return }
            await reloadMetrics()
            try? await Task.sleep(for: .milliseconds(300))
        }
    }
}

/// State of one open trace panel: the recent-traces list, the selected
/// trace's tree, and the selected span.
@MainActor
@Observable
final class TraceBrowser {
    enum Window: String, CaseIterable, Identifiable {
        case any = "Any time"
        case day = "24 hours"
        case week = "7 days"

        var id: String { rawValue }

        var since: Date? {
            switch self {
            case .any: nil
            case .day: Date().addingTimeInterval(-86_400)
            case .week: Date().addingTimeInterval(-7 * 86_400)
            }
        }
    }

    enum SpanFilter: String, CaseIterable, Identifiable {
        case all = "All spans"
        case failures = "Failures"
        case llm = "LLM calls"
        case tools = "Tool calls"

        var id: String { rawValue }

        func matches(_ span: TraceSpan) -> Bool {
            switch self {
            case .all: true
            case .failures: span.status == .error || span.failureClass != nil
            case .llm: span.kind == .llmCall
            case .tools: span.kind == .toolCall
            }
        }
    }

    let api: APIClient
    let baseScope: TraceQuery
    var scoped = true
    var status: TraceStatus?
    var window: Window = .any
    var spanFilter: SpanFilter = .all

    var recent: [TraceRoot] = []
    var total = 0
    var listLoading = false
    var listError: String?

    var selectedTraceID: String?
    var detail: TraceDetail?
    var detailLoading = false
    var detailError: String?
    var selectedSpanID: String?
    var expanded: Set<String> = []

    @ObservationIgnored private var pendingFocus: String?

    init(api: APIClient, target: TraceTarget) {
        self.api = api
        baseScope = target.scope
        selectedTraceID = target.traceID
        pendingFocus = target.focusSpanID
    }

    var hasScope: Bool {
        baseScope.conversationId != nil || baseScope.workflowId != nil || baseScope.agentId != nil
    }

    var scopeLabel: String {
        if let workflowId = baseScope.workflowId { return "This workflow (\(workflowId))" }
        if let conversationId = baseScope.conversationId { return "This conversation (\(conversationId))" }
        if let agentId = baseScope.agentId { return "This agent (\(agentId))" }
        return "All"
    }

    struct ListFilter: Hashable {
        var scoped: Bool
        var status: TraceStatus?
        var window: Window
    }

    var listFilter: ListFilter { ListFilter(scoped: scoped, status: status, window: window) }

    func loadList() async {
        listLoading = true
        defer { listLoading = false }
        let filter = listFilter
        var query = filter.scoped ? baseScope : TraceQuery()
        query.status = filter.status
        query.from = filter.window.since
        do {
            let response = try await api.getTraces(query)
            guard filter == listFilter else { return }
            recent = response.items
            total = response.total
            listError = nil
            if selectedTraceID == nil, let first = recent.first {
                select(trace: first.traceId)
            }
        } catch {
            listError = "Traces could not be loaded: \(error.localizedDescription)"
        }
    }

    func select(trace traceID: String) {
        guard traceID != selectedTraceID || detail == nil else { return }
        selectedTraceID = traceID
        detail = nil
        selectedSpanID = nil
        Task { await loadDetail() }
    }

    func loadDetail() async {
        guard let traceID = selectedTraceID else { return }
        detailLoading = true
        defer { detailLoading = false }
        do {
            let detail = try await api.getTrace(traceID)
            guard traceID == selectedTraceID else { return }
            self.detail = detail
            detailError = nil
            reveal(in: detail)
        } catch let error as APIError where error.statusCode == 404 {
            guard traceID == selectedTraceID else { return }
            detailError = "Trace \(traceID) is not recorded. It may have expired or not been written yet."
        } catch {
            guard traceID == selectedTraceID else { return }
            detailError = "Trace could not be loaded: \(error.localizedDescription)"
        }
    }

    /// Selects the focus, the kept selection, the root cause, or the root, in that
    /// order. A newly selected trace also opens its failure path.
    private func reveal(in detail: TraceDetail) {
        guard let root = detail.root else { return }
        let focus = pendingFocus.flatMap { detail.node(id: $0) != nil ? $0 : nil }
        pendingFocus = nil
        let kept = selectedSpanID.flatMap { detail.node(id: $0)?.id }
        if kept == nil {
            expanded.insert(root.id)
            expanded.formUnion(detail.failurePath)
        }
        let target = focus ?? kept ?? detail.rootCauseSpanID
        if let target, target != kept { expanded.formUnion(Self.ancestors(of: target, in: root)) }
        selectedSpanID = target ?? root.id
    }

    private static func ancestors(of spanID: String, in node: TraceNode) -> [String] {
        if node.id == spanID { return [] }
        for child in node.children {
            if child.id == spanID { return [node.id] }
            let below = ancestors(of: spanID, in: child)
            if !below.isEmpty { return [node.id] + below }
        }
        return []
    }

    var selectedNode: TraceNode? {
        selectedSpanID.flatMap { detail?.node(id: $0) }
    }

    /// Rows of the visible tree. A filter keeps matching spans and their
    /// ancestors, and shows every match regardless of collapsed parents.
    var rows: [(node: TraceNode, depth: Int)] {
        guard let root = detail?.root else { return [] }
        var rows: [(TraceNode, Int)] = []
        func visit(_ node: TraceNode, _ depth: Int) {
            rows.append((node, depth))
            guard spanFilter != .all || expanded.contains(node.id) else { return }
            for child in node.children { visit(child, depth + 1) }
        }
        if spanFilter == .all {
            visit(root, 0)
        } else if let filtered = filter(root) {
            visit(filtered, 0)
        }
        return rows
    }

    private func filter(_ node: TraceNode) -> TraceNode? {
        let children = node.children.compactMap(filter)
        guard spanFilter.matches(node.span) || !children.isEmpty || node.span.parentSpanId == nil else { return nil }
        return TraceNode(span: node.span, children: children)
    }

    func toggle(_ spanID: String) {
        if expanded.contains(spanID) { expanded.remove(spanID) } else { expanded.insert(spanID) }
    }
}
