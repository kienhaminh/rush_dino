import Foundation
import RushDinoCore

enum WorkflowNodeState {
    case done, running, pending, waiting, failed

    var label: String {
        switch self {
        case .done: "Done"
        case .running: "Running"
        case .pending: "Queued"
        case .waiting: "Waiting for you"
        case .failed: "Failed"
        }
    }

    init(attemptStatus: String?) {
        switch attemptStatus?.lowercased() {
        case "completed", "succeeded", "verified", "done": self = .done
        case "running", "executing", "sending": self = .running
        case "failed", "cancelled", "unknown", "lost", "blocked": self = .failed
        case let status? where status.contains("waiting") || status.contains("awaiting"): self = .waiting
        default: self = .pending
        }
    }
}

/// A workflow node with its state and its place on the canvas.
struct WorkflowNodeItem: Identifiable {
    let node: WorkflowNode
    let state: WorkflowNodeState
    let attempt: WorkflowAttempt?
    let attemptCount: Int
    let column: Int
    let row: Double

    var id: String { node.id }
    var title: String { plainName(node.id) }
}

struct WorkflowGraphModel {
    static let nodeWidth: CGFloat = 190
    static let nodeHeight: CGFloat = 76
    static let columnGap: CGFloat = 40
    static let rowGap: CGFloat = 18
    static let padding: CGFloat = 24

    let items: [WorkflowNodeItem]

    init(workflow: WorkflowDetail) {
        let attempts = workflow.currentRevisionAttempts
        let places = Self.layout(workflow.graph.nodes)
        items = workflow.graph.nodes.map { node in
            let own = attempts.filter { $0.nodeId == node.id }
            let latest = own.max { ($0.ordinal ?? 0) < ($1.ordinal ?? 0) } ?? own.last
            let place = places[node.id] ?? (0, 0)
            return WorkflowNodeItem(
                node: node,
                state: WorkflowNodeState(attemptStatus: latest?.status),
                attempt: latest,
                attemptCount: own.count,
                column: place.column,
                row: place.row
            )
        }
    }

    func item(_ id: String) -> WorkflowNodeItem? { items.first { $0.id == id } }

    func origin(_ item: WorkflowNodeItem) -> CGPoint {
        CGPoint(
            x: Self.padding + CGFloat(item.column) * (Self.nodeWidth + Self.columnGap),
            y: Self.padding + CGFloat(item.row) * (Self.nodeHeight + Self.rowGap)
        )
    }

    var worldSize: CGSize {
        let columns = CGFloat(items.map(\.column).max() ?? 0)
        let rows = CGFloat(items.map(\.row).max() ?? 0)
        return CGSize(
            width: Self.padding * 2 + columns * (Self.nodeWidth + Self.columnGap) + Self.nodeWidth,
            height: Self.padding * 2 + rows * (Self.nodeHeight + Self.rowGap) + Self.nodeHeight
        )
    }

    func count(_ state: WorkflowNodeState) -> Int { items.filter { $0.state == state }.count }

    var agentTaskCount: Int { items.filter { $0.node.capability != "function" }.count }
    var functionCount: Int { items.count - agentTaskCount }

    func producer(of input: String, for item: WorkflowNodeItem) -> WorkflowNodeItem? {
        let parents = item.node.dependsOn.compactMap(self.item)
        return parents.first { $0.node.outputs.contains(input) } ?? parents.first
    }

    func consumers(of output: String, from item: WorkflowNodeItem) -> [WorkflowNodeItem] {
        items.filter { $0.node.dependsOn.contains(item.id) && $0.node.inputs.contains(output) }
    }

    /// "Done · 1m 08s", "Running · 0:48", "Waiting for 2 steps".
    func statusLine(_ item: WorkflowNodeItem, now: Date = Date()) -> String {
        switch item.state {
        case .done:
            guard let seconds = Self.seconds(item.attempt, until: nil) else { return "Done" }
            return "Done · \(Self.duration(seconds))"
        case .running:
            guard let seconds = Self.seconds(item.attempt, until: now) else { return "Running" }
            return "Running · \(Self.clock(seconds))"
        case .waiting: return "Waiting for you"
        case .failed: return "Failed"
        case .pending:
            let open = item.node.dependsOn.compactMap(self.item).filter { $0.state != .done }.count
            return open == 0 ? "Queued" : "Waiting for \(open) \(open == 1 ? "step" : "steps")"
        }
    }

    /// Layers by longest path from a root. A node sits at the mean row of its parents, pushed down until it clears the
    /// node above; a root with no parents then settles at the mean row of its children.
    private static func layout(_ nodes: [WorkflowNode]) -> [String: (column: Int, row: Double)] {
        let byID = Dictionary(nodes.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var depth: [String: Int] = [:]
        func resolve(_ id: String, _ path: Set<String>) -> Int {
            if let known = depth[id] { return known }
            guard let node = byID[id], !path.contains(id) else { return 0 }
            let value = node.dependsOn.filter { byID[$0] != nil }.map { resolve($0, path.union([id])) + 1 }.max() ?? 0
            depth[id] = value
            return value
        }
        for node in nodes { _ = resolve(node.id, []) }

        let columns = Dictionary(grouping: nodes, by: { depth[$0.id] ?? 0 })
        var rows: [String: Double] = [:]
        for column in columns.keys.sorted() {
            let members = columns[column] ?? []
            let wanted = members.enumerated().map { index, node in
                (node, mean(node.dependsOn.compactMap { rows[$0] }) ?? Double(index))
            }
            for (node, row) in settle(wanted) { rows[node.id] = row }
        }
        for column in columns.keys.sorted().reversed() {
            let roots = (columns[column] ?? []).filter { $0.dependsOn.isEmpty }
            let children = nodes.filter { child in child.dependsOn.contains { id in roots.contains { $0.id == id } } }
            guard !roots.isEmpty, !children.isEmpty else { continue }
            let wanted = roots.map { root in
                (root, mean(children.filter { $0.dependsOn.contains(root.id) }.compactMap { rows[$0.id] }) ?? rows[root.id] ?? 0)
            }
            for (node, row) in settle(wanted) { rows[node.id] = row }
        }
        let top = rows.values.min() ?? 0
        return Dictionary(nodes.map { ($0.id, (depth[$0.id] ?? 0, (rows[$0.id] ?? 0) - top)) }, uniquingKeysWith: { first, _ in first })
    }

    /// Orders nodes by wanted row and spaces them at least one row apart, then recentres the group on its wants.
    private static func settle(_ wanted: [(WorkflowNode, Double)]) -> [(WorkflowNode, Double)] {
        let sorted = wanted.enumerated().sorted { lhs, rhs in
            lhs.element.1 == rhs.element.1 ? lhs.offset < rhs.offset : lhs.element.1 < rhs.element.1
        }.map(\.element)
        var placed: [(WorkflowNode, Double)] = []
        for (node, row) in sorted {
            placed.append((node, max(row, (placed.last?.1 ?? -.infinity) + 1)))
        }
        let drift = mean(zip(sorted, placed).map { $0.1.1 - $0.0.1 }) ?? 0
        return placed.map { ($0.0, $0.1 - drift) }
    }

    private static func mean(_ values: [Double]) -> Double? {
        values.isEmpty ? nil : values.reduce(0, +) / Double(values.count)
    }

    private static func date(_ raw: String?) -> Date? {
        ServerDate.parse(raw, fraction: .dropped)
    }

    private static func seconds(_ attempt: WorkflowAttempt?, until end: Date?) -> Int? {
        guard let start = date(attempt?.startedAt) else { return nil }
        guard let finish = end ?? date(attempt?.completedAt) else { return nil }
        return max(Int(finish.timeIntervalSince(start)), 0)
    }

    static func duration(_ seconds: Int) -> String {
        if seconds < 60 { return "\(seconds)s" }
        return String(format: "%dm %02ds", seconds / 60, seconds % 60)
    }

    static func clock(_ seconds: Int) -> String {
        String(format: "%d:%02d", seconds / 60, seconds % 60)
    }
}

/// "release_notes" and "release-notes" read as "Release notes".
func plainName(_ raw: String) -> String {
    let words = raw.replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "-", with: " ")
        .split(separator: " ").map { $0 == "macos" ? "macOS" : String($0) }.joined(separator: " ")
    return words.first == "m" && words.hasPrefix("macOS") ? words : words.prefix(1).uppercased() + words.dropFirst()
}

/// "release-readiness#AC-1" reads as "Release readiness · criterion 1".
func specCriterionName(_ reference: String) -> String {
    let parts = reference.split(separator: "#", maxSplits: 1).map(String.init)
    guard parts.count == 2 else { return plainName(reference) }
    let number = parts[1].replacingOccurrences(of: "AC-", with: "")
    return "\(plainName(parts[0])) · criterion \(number)"
}

/// "900" seconds reads as "up to 15 min".
func timeLimitName(_ seconds: Int) -> String {
    if seconds >= 3600, seconds % 3600 == 0 { return "up to \(seconds / 3600) h" }
    if seconds % 60 == 0 { return "up to \(seconds / 60) min" }
    return "up to \(seconds) s"
}
