import RushDinoCore
import SwiftUI

/// Read-only trace inspector: recent traces, the selected trace's span
/// tree with its failure path highlighted, and the selected span's detail.
struct TracePanel: View {
    @State private var browser: TraceBrowser
    let close: () -> Void

    init(api: APIClient, target: TraceTarget, close: @escaping () -> Void) {
        _browser = State(initialValue: TraceBrowser(api: api, target: target))
        self.close = close
    }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            Rectangle().fill(Theme.ridge).frame(height: 1)
            HStack(spacing: 0) {
                TraceRecentList(browser: browser)
                    .frame(width: 280)
                    .background(Theme.panel)
                Rectangle().fill(Theme.ridge).frame(width: 1)
                TraceTreeView(browser: browser)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                Rectangle().fill(Theme.ridge).frame(width: 1)
                Group {
                    if let node = browser.selectedNode {
                        TraceSpanDetail(span: node.span, isRootCause: node.id == browser.detail?.rootCauseSpanID)
                    } else {
                        Meta(text: "Select a span.")
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                }
                .frame(width: 360)
                .background(Theme.panel.opacity(0.45))
            }
        }
        .background(Theme.ink)
        .foregroundStyle(Theme.bone)
        .task(id: browser.listFilter) { await browser.loadList() }
        .task { await browser.loadDetail() }
    }

    private var toolbar: some View {
        HStack(spacing: 12) {
            Eyebrow(text: "Trace")
            if let traceID = browser.selectedTraceID {
                Meta(text: traceID).textSelection(.enabled).lineLimit(1)
            }
            Spacer()
            Picker("Spans", selection: $browser.spanFilter) {
                ForEach(TraceBrowser.SpanFilter.allCases) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .frame(width: 340)
            Button {
                Task {
                    await browser.loadList()
                    await browser.loadDetail()
                }
            } label: {
                Image(systemName: "arrow.clockwise")
            }
            .buttonStyle(.borderless)
            .hoverHint("Refresh")
            Button("Done", action: close)
                .keyboardShortcut(.cancelAction)
        }
        .padding(.horizontal, 16)
        .frame(height: 44)
    }
}

private struct TraceRecentList: View {
    @Bindable var browser: TraceBrowser

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 8) {
                Eyebrow(text: "Recent traces · \(browser.total)")
                if browser.hasScope {
                    Picker("Scope", selection: $browser.scoped) {
                        Text(browser.scopeLabel).tag(true)
                        Text("All traces").tag(false)
                    }
                    .labelsHidden()
                }
                HStack(spacing: 8) {
                    Picker("Status", selection: $browser.status) {
                        Text("Any status").tag(TraceStatus?.none)
                        Text("Errors").tag(TraceStatus?.some(.error))
                        Text("Running").tag(TraceStatus?.some(.running))
                        Text("OK").tag(TraceStatus?.some(.ok))
                    }
                    .labelsHidden()
                    Picker("Time", selection: $browser.window) {
                        ForEach(TraceBrowser.Window.allCases) { Text($0.rawValue).tag($0) }
                    }
                    .labelsHidden()
                }
            }
            .controlSize(.small)
            .padding(12)
            Rectangle().fill(Theme.ridge).frame(height: 1)
            if let error = browser.listError {
                Text(error)
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.brick)
                    .padding(12)
            }
            ScrollView {
                LazyVStack(spacing: 6) {
                    ForEach(browser.recent) { root in
                        Button { browser.select(trace: root.traceId) } label: {
                            TraceRootRow(root: root, selected: root.traceId == browser.selectedTraceID)
                        }
                        .buttonStyle(.plain)
                    }
                    if browser.recent.isEmpty && !browser.listLoading {
                        Meta(text: "No traces match.").padding(.top, 20)
                    }
                }
                .padding(10)
            }
        }
    }
}

private struct TraceRootRow: View {
    let root: TraceRoot
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                TraceStatusBadge(status: root.status)
                Text(root.name)
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .lineLimit(1)
                Spacer(minLength: 0)
            }
            if let failure = root.failureClass {
                Text(failure.label).font(.system(size: Theme.micro)).foregroundStyle(Theme.brick)
            }
            Meta(text: [
                shortTime(root.startedAt),
                root.durationMs.map(formatDuration),
                "\(root.spanCount) spans",
                root.costMicroUsd > 0 ? formatCost(root.costMicroUsd) : nil,
            ].compactMap { $0 }.joined(separator: " · "))
            .lineLimit(1)
        }
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(fill: selected ? Theme.muted : Theme.panel)
        .contentShape(Rectangle())
    }
}

private struct TraceTreeView: View {
    @Bindable var browser: TraceBrowser

    var body: some View {
        if let error = browser.detailError {
            VStack(spacing: 8) {
                Image(systemName: "exclamationmark.triangle").foregroundStyle(Theme.amber)
                Text(error).font(.system(size: Theme.secondary)).multilineTextAlignment(.center)
            }
            .padding(24)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let detail = browser.detail, let root = detail.root {
            VStack(alignment: .leading, spacing: 0) {
                TraceSummary(root: root, detail: detail) { spanID in
                    browser.selectedSpanID = spanID
                }
                Rectangle().fill(Theme.ridge).frame(height: 1)
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 1) {
                        ForEach(browser.rows, id: \.node.id) { row in
                            TraceSpanRow(
                                node: row.node,
                                depth: row.depth,
                                total: root.span.durationMs,
                                expanded: browser.spanFilter != .all || browser.expanded.contains(row.node.id),
                                onFailurePath: detail.failurePath.contains(row.node.id),
                                isRootCause: row.node.id == detail.rootCauseSpanID,
                                selected: row.node.id == browser.selectedSpanID,
                                toggle: { browser.toggle(row.node.id) },
                                select: { browser.selectedSpanID = row.node.id }
                            )
                        }
                    }
                    .padding(10)
                }
            }
        } else if browser.detailLoading {
            ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            Meta(text: browser.selectedTraceID == nil ? "Pick a trace on the left." : "This trace has no spans.")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

private struct TraceSummary: View {
    let root: TraceNode
    let detail: TraceDetail
    let selectSpan: (String) -> Void

    private var llmSpans: [TraceSpan] { detail.spans.filter { $0.kind == .llmCall } }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                TraceStatusBadge(status: root.span.status)
                Text(root.span.name).font(.system(size: Theme.headline, weight: .semibold)).lineLimit(1)
                Meta(text: root.span.kind.label)
            }
            Meta(text: [
                shortTime(root.span.startedAt),
                root.span.durationMs.map(formatDuration),
                "\(detail.spans.count) spans",
                "\(llmSpans.count) LLM calls",
                formatTokens(llmSpans.compactMap(\.promptTokens).reduce(0, +), llmSpans.compactMap(\.completionTokens).reduce(0, +)),
                formatCost(llmSpans.compactMap(\.costMicroUsd).reduce(0, +)),
            ].compactMap { $0 }.joined(separator: " · "))
            if let causeID = detail.rootCauseSpanID, let cause = detail.node(id: causeID)?.span {
                Button { selectSpan(causeID) } label: {
                    Label {
                        Text("Failed at \(cause.kind.label.lowercased()) “\(cause.name)”"
                            + (cause.failureClass.map { " · \($0.label)" } ?? ""))
                    } icon: {
                        Image(systemName: "exclamationmark.triangle.fill")
                    }
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.brick)
                }
                .buttonStyle(.plain)
                .help("Select the failing span")
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
    }
}

private struct TraceSpanRow: View {
    let node: TraceNode
    let depth: Int
    let total: Int?
    let expanded: Bool
    let onFailurePath: Bool
    let isRootCause: Bool
    let selected: Bool
    let toggle: () -> Void
    let select: () -> Void

    private var span: TraceSpan { node.span }

    var body: some View {
        HStack(spacing: 6) {
            Group {
                if node.children.isEmpty {
                    Color.clear
                } else {
                    Button(action: toggle) {
                        Image(systemName: expanded ? "chevron.down" : "chevron.right")
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundStyle(Theme.ash)
                            .frame(width: 14, height: 14)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .hoverHint(expanded ? "Collapse" : "Expand")
                }
            }
            .frame(width: 14)
            Image(systemName: kindSymbol(span.kind))
                .font(.system(size: 11))
                .foregroundStyle(onFailurePath ? Theme.brick : Theme.ash)
                .frame(width: 16)
            Text(span.name)
                .font(.system(size: Theme.secondary, weight: isRootCause ? .semibold : .regular))
                .foregroundStyle(onFailurePath ? Theme.brick : Theme.bone)
                .lineLimit(1)
            if isRootCause {
                Eyebrow(text: "root cause", color: Theme.brick)
            }
            if let failure = span.failureClass {
                Text(failure.label)
                    .font(.system(size: 9, weight: .semibold, design: .monospaced))
                    .foregroundStyle(Theme.brick)
                    .padding(.horizontal, 5)
                    .padding(.vertical, 2)
                    .background(Theme.brick.opacity(0.12), in: RoundedRectangle(cornerRadius: 4))
            } else if span.status == .running {
                TraceStatusBadge(status: span.status)
            }
            Spacer(minLength: 8)
            if let tokens = formatTokens(span.promptTokens, span.completionTokens) {
                Meta(text: tokens)
            }
            DurationBar(duration: span.durationMs, total: total, tint: onFailurePath ? Theme.brick : Theme.moss)
        }
        .padding(.leading, CGFloat(depth) * 16 + 6)
        .padding(.trailing, 8)
        .frame(height: 26)
        .background(
            selected ? Theme.muted : (isRootCause ? Theme.errorSurface : Color.clear),
            in: RoundedRectangle(cornerRadius: 4)
        )
        .contentShape(Rectangle())
        .onTapGesture(perform: select)
    }
}

private struct DurationBar: View {
    let duration: Int?
    let total: Int?
    let tint: Color

    var body: some View {
        HStack(spacing: 6) {
            ZStack(alignment: .leading) {
                Capsule().fill(Theme.ridge)
                if let duration, let total, total > 0 {
                    Capsule().fill(tint.opacity(0.7))
                        .frame(width: max(2, 60 * min(1, CGFloat(duration) / CGFloat(total))))
                }
            }
            .frame(width: 60, height: 4)
            Meta(text: duration.map(formatDuration) ?? "—")
                .frame(width: 56, alignment: .trailing)
        }
    }
}

private struct TraceSpanDetail: View {
    let span: TraceSpan
    let isRootCause: Bool

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Eyebrow(text: span.kind.label + (isRootCause ? " · root cause" : ""),
                        color: isRootCause ? Theme.brick : Theme.ash)
                Text(span.name)
                    .font(.system(size: Theme.title, weight: .semibold))
                    .textSelection(.enabled)
                HStack(spacing: 8) {
                    TraceStatusBadge(status: span.status)
                    if let failure = span.failureClass {
                        Text(failure.label).font(.system(size: Theme.secondary)).foregroundStyle(Theme.brick)
                    }
                }
                section("Timing", [
                    ("Started", span.startedAt),
                    ("Ended", span.endedAt ?? "—"),
                    ("Duration", span.durationMs.map(formatDuration) ?? "—"),
                ])
                if span.provider != nil || span.model != nil || span.promptTokens != nil {
                    section("Model", [
                        ("Provider", span.provider),
                        ("Model", span.model),
                        ("Auth", span.authMethod),
                        ("Prompt tokens", span.promptTokens.map(String.init)),
                        ("Completion tokens", span.completionTokens.map(String.init)),
                        ("Cache read", span.cacheReadTokens.map(String.init)),
                        ("Cache write", span.cacheWriteTokens.map(String.init)),
                        ("Cost", span.costMicroUsd.map(formatCost)),
                    ].compactMap { label, value in value.map { (label, $0) } })
                }
                let attribution: [(String, String)] = [
                    ("Conversation", span.conversationId),
                    ("Plan", span.planId),
                    ("Node attempt", span.nodeAttemptId),
                    ("Cron job", span.cronJobId),
                    ("Project", span.projectId),
                    ("Agent", span.agentId),
                    ("Epoch", span.epochId),
                    ("Span", span.spanId),
                ].compactMap { label, value in value.map { (label, $0) } }
                section("Attribution", attribution + (span.retentionPin ? [("Retention", "Pinned")] : []))
                if let excerpt = span.inputExcerpt, !excerpt.isEmpty { excerptBlock("Input", excerpt) }
                if let excerpt = span.outputExcerpt, !excerpt.isEmpty { excerptBlock("Output", excerpt) }
                if let attributes = span.attributes, let text = attributes.prettyPrinted {
                    excerptBlock("Attributes", text)
                }
            }
            .padding(18)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func section(_ title: String, _ rows: [(String, String)]) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Eyebrow(text: title)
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

    private func excerptBlock(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Eyebrow(text: title)
            Text(text)
                .font(.system(size: Theme.micro, design: .monospaced))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .padding(9)
                .frame(maxWidth: .infinity, alignment: .leading)
                .card(fill: Theme.ink)
        }
    }
}

struct TraceStatusBadge: View {
    let status: TraceStatus

    private var tint: Color {
        switch status {
        case .ok: Theme.moss
        case .error: Theme.brick
        case .running: Theme.amber
        case .unknown: Theme.ash
        }
    }

    var body: some View {
        Text(status.rawValue.uppercased())
            .font(.system(size: 9, weight: .semibold, design: .monospaced))
            .tracking(0.5)
            .foregroundStyle(tint)
            .padding(.horizontal, 6)
            .padding(.vertical, 3)
            .background(tint.opacity(0.1), in: RoundedRectangle(cornerRadius: 4))
    }
}

private func kindSymbol(_ kind: TraceSpanKind) -> String {
    switch kind {
    case .request: "person.crop.circle"
    case .planRun: "point.3.connected.trianglepath.dotted"
    case .nodeAttempt: "circle.hexagongrid"
    case .delegation: "arrow.triangle.branch"
    case .codingAgentRun: "chevron.left.forwardslash.chevron.right"
    case .llmCall: "sparkles"
    case .toolCall: "wrench.and.screwdriver"
    case .control: "hand.raised"
    case .command: "terminal"
    case .script: "curlybraces"
    case .process: "gearshape.2"
    case .verification: "checkmark.seal"
    case .unknown: "circle.dotted"
    }
}

private func formatDuration(_ ms: Int) -> String {
    if ms < 1000 { return "\(ms) ms" }
    let seconds = Double(ms) / 1000
    if seconds < 60 { return String(format: "%.1f s", seconds) }
    return "\(Int(seconds) / 60)m \(Int(seconds) % 60)s"
}

private func formatCost(_ microUsd: Int) -> String {
    let usd = Double(microUsd) / 1_000_000
    return usd < 0.01 && usd > 0 ? String(format: "$%.4f", usd) : String(format: "$%.2f", usd)
}

private func formatTokens(_ prompt: Int?, _ completion: Int?) -> String? {
    guard prompt != nil || completion != nil else { return nil }
    return "\(prompt ?? 0)→\(completion ?? 0) tok"
}

private extension JSONValue {
    var prettyPrinted: String? {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return (try? encoder.encode(self)).flatMap { String(data: $0, encoding: .utf8) }
    }
}
