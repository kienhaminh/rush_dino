import RushDinoCore
import SwiftUI

/// A command task's executions from Activity: the script/child tree with
/// status and remaining wait, and the selected execution's failure
/// evidence, artifacts, reconciliation and lifecycle history.
struct TaskActivityPanel: View {
    @Bindable var store: AppStore
    @State private var inspector: TaskActivityInspector

    init(store: AppStore, api: APIClient, target: TaskActivityTarget) {
        self.store = store
        _inspector = State(initialValue: TaskActivityInspector(api: api, target: target))
    }

    private var timeline: CommandTimeline { inspector.timeline }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            Rectangle().fill(Theme.border).frame(height: 1)
            HStack(spacing: 0) {
                ExecutionTree(inspector: inspector)
                    .frame(width: 340)
                    .background(Theme.surface)
                Rectangle().fill(Theme.border).frame(width: 1)
                Group {
                    if let id = inspector.selectedExecutionID, let node = timeline.execution(id) {
                        ExecutionDetail(store: store, inspector: inspector, node: node)
                    } else {
                        Meta(text: inspector.loading ? "Loading…" : "No executions yet.")
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(Theme.canvas)
        .foregroundStyle(Theme.text)
        .task { await inspector.refresh() }
        .onChange(of: store.commandEventCursors[timeline.taskID]) { _, cursor in
            guard let cursor, cursor > timeline.cursor else { return }
            Task { await inspector.refresh() }
        }
        .onChange(of: store.socketGeneration) {
            Task { await inspector.refresh() }
        }
    }

    private var toolbar: some View {
        HStack(spacing: 12) {
            SectionTitle(text: "Activity")
            Meta(text: timeline.taskID).textSelection(.enabled).lineLimit(1)
            if let task = timeline.task {
                TaskLifecycleBadge(lifecycle: task.lifecycle)
            }
            if let error = inspector.error {
                Text(error).font(.system(size: Theme.micro)).foregroundStyle(Theme.danger).lineLimit(1)
            }
            Spacer()
            Meta(text: "\(timeline.events.count) steps · cursor \(timeline.cursor)")
            Button {
                Task { await inspector.refresh() }
            } label: {
                Image(systemName: "arrow.clockwise")
            }
            .buttonStyle(.icon)
            .hoverHint("Refresh")
            Button("Done") { store.taskActivityTarget = nil }
                .keyboardShortcut(.cancelAction)
        }
        .padding(.horizontal, 16)
        .frame(height: 44)
    }
}

private struct ExecutionTree: View {
    let inspector: TaskActivityInspector

    private var rows: [(node: ExecutionNode, depth: Int)] {
        var rows: [(ExecutionNode, Int)] = []
        var seen: Set<String> = []
        func visit(_ node: ExecutionNode, _ depth: Int) {
            guard seen.insert(node.id).inserted else { return }
            rows.append((node, depth))
            for child in inspector.timeline.children(of: node.id) { visit(child, depth + 1) }
        }
        inspector.timeline.roots.forEach { visit($0, 0) }
        return rows
    }

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 4) {
                    TaskLifecycleHistory(timeline: inspector.timeline)
                    VerificationList(inspector: inspector)
                    SectionTitle(text: "Executions", size: .panel, count: inspector.timeline.executions.count)
                        .padding(.bottom, 4)
                    ForEach(rows, id: \.node.id) { row in
                        Button { inspector.select(row.node.id) } label: {
                            ExecutionRow(
                                node: row.node,
                                check: inspector.timeline.check(ofExecution: row.node.id),
                                failedChildren: inspector.timeline.failedChildren(of: row.node.id).count,
                                now: context.date,
                                selected: row.node.id == inspector.selectedExecutionID
                            )
                            .padding(.leading, CGFloat(row.depth) * 16)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(12)
            }
        }
    }
}

private struct ExecutionRow: View {
    let node: ExecutionNode
    let check: VerificationCheck?
    let failedChildren: Int
    let now: Date
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Image(systemName: node.kind == "script" ? "curlybraces" : "gearshape.2")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.textMuted)
                Text(executionTitle(node, check: check))
                    .font(.system(size: Theme.secondary, weight: .medium))
                Meta(text: String(node.id.suffix(8)))
                Spacer(minLength: 0)
                LifecycleBadge(lifecycle: node.lifecycle)
            }
            HStack(spacing: 8) {
                if failedChildren > 0 {
                    Text("\(failedChildren) failed \(failedChildren == 1 ? "child" : "children")")
                        .font(.system(size: Theme.micro, weight: .semibold))
                        .foregroundStyle(Theme.danger)
                }
                if let wait = node.remainingWait(now: now) {
                    Meta(text: "\(formatWait(wait)) left")
                }
                if let code = node.exitCode {
                    Meta(text: "exit \(code)")
                }
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: selected ? Theme.fill : Theme.surface)
        .contentShape(Rectangle())
    }
}

struct LifecycleBadge: View {
    let lifecycle: ExecutionLifecycle

    private var tint: Color {
        switch lifecycle {
        case .succeeded, .cancelled: Theme.success
        case .running, .queued, .stopRequested, .cleaningUp: Tone.live.text
        case .awaitingApproval, .unknown, .cleanupUnconfirmed: Theme.attention
        case .failed, .expired: Theme.danger
        case .reconciled: lifecycle.isFailure ? Theme.danger : Theme.success
        case .other: Theme.textMuted
        }
    }

    var body: some View {
        Text(lifecycle.label.uppercased())
            .font(.system(size: 9, weight: .semibold, design: .monospaced))
            .tracking(0.5)
            .foregroundStyle(tint)
            .padding(.horizontal, 6)
            .padding(.vertical, 3)
            .background(tint.opacity(0.1), in: RoundedRectangle(cornerRadius: 4))
    }
}

struct TaskLifecycleBadge: View {
    let lifecycle: TaskLifecycle

    private var tint: Color {
        switch lifecycle {
        case .verified: Theme.success
        case .failed, .expired: Theme.danger
        case .cancelled, .other: Theme.textMuted
        case .queued, .running, .awaitingAgent, .verifying, .cancelling: Tone.live.text
        case .awaitingApproval, .unknown, .interrupted: Theme.attention
        }
    }

    var body: some View {
        Text(lifecycle.label.uppercased())
            .font(.system(size: 9, weight: .semibold, design: .monospaced))
            .tracking(0.5)
            .foregroundStyle(tint)
            .padding(.horizontal, 6)
            .padding(.vertical, 3)
            .background(tint.opacity(0.1), in: RoundedRectangle(cornerRadius: 4))
    }
}

private struct TaskLifecycleHistory: View {
    let timeline: CommandTimeline

    var body: some View {
        let steps = timeline.taskHistory
        if !steps.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                SectionTitle(text: "Task lifecycle", size: .panel)
                ForEach(steps) { step in
                    HStack(spacing: 8) {
                        Meta(text: "#\(step.cursor)")
                        TaskLifecycleBadge(lifecycle: TaskLifecycle(state: step.state ?? "", interruptedAt: nil))
                        if let version = step.detail?["version"]?.intValue { Meta(text: "v\(version)") }
                        Spacer()
                        Meta(text: shortTime(step.createdAt))
                    }
                }
            }
            .padding(.bottom, 8)
        }
    }
}

private struct VerificationList: View {
    let inspector: TaskActivityInspector

    var body: some View {
        let runs = inspector.timeline.verifications
        if !runs.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                SectionTitle(text: "Verifications", size: .panel, count: runs.count)
                ForEach(runs.reversed()) { run in
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 6) {
                            Image(systemName: "checkmark.seal")
                                .font(.system(size: 11))
                                .foregroundStyle(Theme.textMuted)
                            Text(run.outcomeLabel).font(.system(size: Theme.secondary, weight: .medium))
                            Meta(text: String(run.id.suffix(8)))
                            Spacer(minLength: 0)
                            VerificationBadge(run: run)
                        }
                        ForEach(run.checks) { check in
                            Button {
                                if let id = check.executionId { inspector.select(id) }
                            } label: {
                                HStack(spacing: 6) {
                                    Meta(text: check.checkId)
                                    Text(check.result.replacingOccurrences(of: "_", with: " "))
                                        .font(.system(size: Theme.micro, weight: .semibold))
                                        .foregroundStyle(check.result == "passed" ? Theme.success
                                            : check.result == "running" ? Tone.live.text : Theme.danger)
                                    if let code = check.exitCode { Meta(text: "exit \(code)") }
                                }
                            }
                            .buttonStyle(.plain)
                            .disabled(check.executionId == nil)
                        }
                        if let receipt = run.receiptSha256 {
                            Meta(text: "receipt \(receipt.prefix(12))")
                        }
                    }
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .card(fill: Theme.surface)
                }
            }
            .padding(.bottom, 8)
        }
    }
}

private struct VerificationBadge: View {
    let run: VerificationRun

    private var tint: Color { run.passed ? Theme.success : run.state == "running" ? Tone.live.text : Theme.danger }

    var body: some View {
        Text((run.state == "running" ? "Verifying" : run.passed ? "Passed" : "Failed").uppercased())
            .font(.system(size: 9, weight: .semibold, design: .monospaced))
            .tracking(0.5)
            .foregroundStyle(tint)
            .padding(.horizontal, 6)
            .padding(.vertical, 3)
            .background(tint.opacity(0.1), in: RoundedRectangle(cornerRadius: 4))
    }
}

private func executionTitle(_ node: ExecutionNode, check: VerificationCheck?) -> String {
    if let check { return "Check \(check.checkId)" }
    return node.kind == "script" ? "Script" : "Process"
}

private struct ExecutionDetail: View {
    let store: AppStore
    let inspector: TaskActivityInspector
    let node: ExecutionNode

    private var timeline: CommandTimeline { inspector.timeline }
    private var execution: JSONValue? { inspector.inspection?.execution }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                header
                if [.unknown, .cleanupUnconfirmed].contains(node.lifecycle) {
                    Label(
                        "Owned processes may still be acting. Nothing is replayed automatically; an operator reconciles this outcome.",
                        systemImage: "exclamationmark.triangle.fill"
                    )
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.attention)
                }
                status
                failedChildren
                calls
                output
                artifacts
                reconciliations
                history
                if let error = inspector.detailError {
                    Text(error).font(.system(size: Theme.micro)).foregroundStyle(Theme.danger)
                }
            }
            .padding(18)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .task(id: node.version) { await inspector.loadDetail() }
    }

    private var header: some View {
        HStack(spacing: 10) {
            Text(executionTitle(node, check: timeline.check(ofExecution: node.id)))
                .font(.system(size: Theme.title, weight: .semibold))
            LifecycleBadge(lifecycle: node.lifecycle)
            Meta(text: node.id).textSelection(.enabled)
            Spacer()
            if let parent = node.parentID, timeline.execution(parent) != nil {
                Button("Parent script") { inspector.select(parent) }
                    .controlSize(.small)
            }
            Button {
                store.openExecutionTrace(
                    traceID: inspector.inspection?.trace?.traceId ?? node.traceId,
                    spanID: inspector.inspection?.trace?.spanId ?? node.spanId
                )
            } label: {
                Label("Open trace", systemImage: "point.3.connected.trianglepath.dotted")
            }
            .controlSize(.small)
            .disabled((inspector.inspection?.trace?.traceId ?? node.traceId) == nil)
        }
    }

    private var status: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            DetailSection(title: "Status", rows: [
                ("State", node.state.replacingOccurrences(of: "_", with: " ")),
                ("Remaining wait", node.remainingWait(now: context.date).map(formatWait)),
                ("Deadline", node.deadlineAt),
                ("Root exit", exitText),
                ("Cleanup", node.cleanup?.replacingOccurrences(of: "_", with: " ")),
                ("Stop reason", node.stopReason?.replacingOccurrences(of: "_", with: " ")),
                ("Stop requested", node.stopRequestedAt),
                ("Outcome", node.outcome?.replacingOccurrences(of: "_", with: " ")),
                ("Backend", "process_supervisor"),
                ("Policy", node.policySha256.map { String($0.prefix(16)) }),
                ("Helper", node.helperSha256.map { String($0.prefix(16)) }),
            ].compactMap { label, value in value.map { (label, $0) } })
        }
    }

    private var exitText: String? {
        switch (node.exitCode, node.exitSignal) {
        case (let code?, _): "code \(code)"
        case (nil, let signal?): "signal \(signal)"
        default: nil
        }
    }

    @ViewBuilder private var failedChildren: some View {
        let failed = timeline.failedChildren(of: node.id)
        if !failed.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                SectionTitle(text: "Failed children", size: .panel, count: failed.count, color: Theme.danger)
                if node.lifecycle == .succeeded {
                    Meta(text: "The script returned normally; these children still failed.")
                }
                ForEach(failed) { call in CallRow(call: call, timeline: timeline, inspector: inspector) }
            }
        }
    }

    @ViewBuilder private var calls: some View {
        if !node.calls.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                SectionTitle(text: "Calls", size: .panel, count: node.calls.count)
                ForEach(node.calls) { call in CallRow(call: call, timeline: timeline, inspector: inspector) }
            }
        }
    }

    @ViewBuilder private var output: some View {
        let stdout = execution?["output"]?["stdout"]?["content"]?.stringValue ?? ""
        let stderr = execution?["output"]?["stderr"]?["content"]?.stringValue ?? ""
        if !stdout.isEmpty { ExcerptBlock(title: "Stdout", text: stdout) }
        if !stderr.isEmpty { ExcerptBlock(title: "Stderr", text: stderr) }
        if let script = execution?["script"], let completion = script["completion"]?.stringValue {
            DetailSection(title: "Script outcome", rows: [
                ("Completion", completion),
                ("Reason", script["reason"]?.stringValue),
                ("Failed children", script["failedChildren"]?.intValue.map(String.init)),
                ("Pending children", script["pendingChildren"]?.intValue.map(String.init)),
            ].compactMap { label, value in value.map { (label, $0) } })
        }
    }

    @ViewBuilder private var artifacts: some View {
        let listed = inspector.inspection?.artifacts ?? []
        if !listed.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                SectionTitle(text: "Artifacts", size: .panel, count: listed.count)
                ForEach(listed, id: \.self) { artifact in
                    let id = artifact["artifactId"]?.stringValue ?? ""
                    HStack(spacing: 8) {
                        Image(systemName: "doc.text").foregroundStyle(Theme.textMuted)
                        Text(artifact["displayName"]?.stringValue ?? id)
                            .font(.system(size: Theme.secondary))
                        Meta(text: [
                            artifact["mimeType"]?.stringValue,
                            artifact["sizeBytes"]?.intValue.map { "\($0) B" },
                            artifact["sha256"]?.stringValue.map { "sha256 \($0.prefix(12))" },
                        ].compactMap { $0 }.joined(separator: " · "))
                        Spacer()
                        Button("View") { Task { await inspector.openArtifact(id) } }
                            .controlSize(.small)
                            .disabled(artifact["state"]?.stringValue == "expired")
                    }
                }
                if let open = inspector.artifact {
                    ExcerptBlock(
                        title: (open.artifact["displayName"]?.stringValue ?? "Artifact")
                            + (open.truncated ? " · truncated" : ""),
                        text: open.contentEncoding == "utf8" ? open.content : "base64 · \(open.content.prefix(400))…"
                    )
                    Button("Close") { inspector.closeArtifact() }.controlSize(.small)
                }
            }
        }
    }

    @ViewBuilder private var reconciliations: some View {
        let entries = inspector.inspection?.reconciliations ?? []
        if !entries.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                SectionTitle(text: "Reconciliation", size: .panel)
                ForEach(entries, id: \.self) { entry in
                    DetailSection(title: entry["createdAt"]?.stringValue ?? "", rows: [
                        ("Disposition", entry["disposition"]?.stringValue),
                        ("Outcome", entry["outcome"]?.stringValue),
                        ("From", entry["priorState"]?.stringValue),
                        ("To", entry["resultingState"]?.stringValue),
                        ("Resolver", entry["resolver"]?.stringValue),
                        ("Note", entry["note"]?.stringValue),
                    ].compactMap { label, value in value.map { (label, $0) } })
                }
            }
        }
    }

    private var history: some View {
        VStack(alignment: .leading, spacing: 4) {
            SectionTitle(text: "History", size: .panel)
            ForEach(timeline.history(of: node.id)) { event in
                HStack(spacing: 8) {
                    Meta(text: "#\(event.cursor)")
                    Text(event.kind.label).font(.system(size: Theme.micro))
                    Text((event.state ?? "").replacingOccurrences(of: "_", with: " "))
                        .font(.system(size: Theme.micro, weight: .semibold))
                    if let cleanup = event.detail?["cleanup"]?.stringValue {
                        Meta(text: "cleanup \(cleanup.replacingOccurrences(of: "_", with: " "))")
                    }
                    if let outcome = event.detail?["outcome"]?.stringValue {
                        Meta(text: outcome.replacingOccurrences(of: "_", with: " "))
                    }
                    Spacer()
                    Meta(text: shortTime(event.createdAt))
                }
            }
        }
    }
}

private struct CallRow: View {
    let call: ScriptCall
    let timeline: CommandTimeline
    let inspector: TaskActivityInspector

    private var child: ExecutionNode? { call.childExecutionId.flatMap(timeline.execution) }

    var body: some View {
        HStack(spacing: 8) {
            Meta(text: "#\(call.sequence)")
            Text(call.commandId).font(.system(size: Theme.secondary, design: .monospaced))
            Text(call.errorCode ?? call.status.replacingOccurrences(of: "_", with: " "))
                .font(.system(size: Theme.micro, weight: .semibold))
                .foregroundStyle(call.status == "failed" ? Theme.danger : Theme.textMuted)
            if let effect = call.invocationId.flatMap(timeline.effect(ofInvocation:)) {
                Meta(text: effect.summary).lineLimit(1).truncationMode(.middle)
            }
            if call.replayed { Meta(text: "replayed") }
            if let recovered = call.recovered { Meta(text: "recovered \(recovered)") }
            Spacer()
            if let child {
                Button { inspector.select(child.id) } label: {
                    LifecycleBadge(lifecycle: child.lifecycle)
                }
                .buttonStyle(.plain)
                .hoverHint("Open this child")
            }
        }
        .padding(.vertical, 3)
    }
}

private struct DetailSection: View {
    let title: String
    let rows: [(String, String)]

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            SectionTitle(text: title, size: .panel)
            ForEach(rows, id: \.0) { label, value in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Meta(text: label).frame(width: 118, alignment: .leading)
                    Text(value)
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .textSelection(.enabled)
                        .lineLimit(2)
                }
            }
        }
    }
}

private struct ExcerptBlock: View {
    let title: String
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            SectionTitle(text: title, size: .panel)
            ScrollView {
                Text(text)
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: 180)
            .padding(9)
            .card(fill: Theme.canvas)
        }
    }
}

private func formatWait(_ seconds: TimeInterval) -> String {
    let total = Int(seconds)
    return total < 60 ? "\(total)s" : "\(total / 60)m \(total % 60)s"
}
