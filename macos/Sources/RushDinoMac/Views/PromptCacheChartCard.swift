import Charts
import RushDinoCore
import SwiftUI

struct PromptCacheChartCard: View {
    @Bindable var store: AppStore
    @State private var conversationID: String?
    @State private var report: PromptCacheReport?
    @State private var loading = false
    @State private var error: String?
    @State private var requestID = UUID()

    private var requestKey: String {
        "\(store.metricsRange.rawValue)/\(conversationID ?? "")/\(store.metricsLoading)"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                SectionTitle(text: "Prompt cache effectiveness", size: .panel)
                Spacer()
                if loading { ProgressView().controlSize(.mini) }
                if let report, !report.conversations.isEmpty {
                    MenuPicker("Conversation", selection: Binding(
                        get: { conversationID ?? report.selectedConversationId ?? "" },
                        set: { conversationID = $0 }
                    ), options: report.conversations.map(\.id)) { id in
                        let conversation = report.conversations.first { $0.id == id }
                        return conversation.map { $0.title.isEmpty ? $0.id : $0.title } ?? id
                    }
                    .frame(maxWidth: 320)
                }
            }
            if let error {
                HStack {
                    Meta(text: error)
                    Button("Retry") { Task { await load() } }
                }
            } else if let report {
                PromptCacheReportView(report: report)
            } else if !loading {
                Meta(text: "No measured calls available.")
            }
        }
        .padding(14)
        .card(fill: Theme.surface)
        .task(id: requestKey) {
            guard !store.metricsLoading else { return }
            await load()
        }
    }

    private func load() async {
        guard let api = store.api else { return }
        let key = requestKey
        let request = UUID()
        requestID = request
        loading = true
        error = nil
        do {
            let result = try await api.getPromptCacheMetrics(
                range: store.metricsRange,
                tzOffsetMinutes: TimeZone.current.secondsFromGMT() / 60,
                conversationID: conversationID
            )
            guard !Task.isCancelled, key == requestKey, request == requestID else { return }
            report = result
            loading = false
        } catch {
            guard !Task.isCancelled, key == requestKey, request == requestID else { return }
            loading = false
            self.error = "Prompt cache data could not be loaded."
        }
    }
}

struct PromptCacheReportView: View {
    let report: PromptCacheReport
    @State private var selectedCall: Int?

    private var samples: [CacheSample] {
        var segment = 0
        var previous: PromptCachePoint?
        return report.points.map { point in
            if point.uncachedTokens == nil || previous?.uncachedTokens == nil
                || previous?.model != point.model || previous?.provider != point.provider {
                segment += 1
            }
            previous = point
            return CacheSample(point: point, segment: segment)
        }
    }

    private var callDomain: ClosedRange<Int> {
        let first = report.points.first?.callIndex ?? 1
        let last = report.points.last?.callIndex ?? first
        return first == last ? (first - 1)...(last + 1) : first...last
    }

    private var callTicks: [Int] {
        guard let first = report.points.first?.callIndex, let last = report.points.last?.callIndex else { return [] }
        var ticks = Array(stride(from: first, through: last, by: max(1, (last - first + 4) / 5)))
        if ticks.last != last { ticks.append(last) }
        return ticks
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Meta(text: "Provider-reported input per model call in this conversation. The shaded gap is input read from cache.")
            if report.points.isEmpty {
                Meta(text: "No retained calls with measured input in this period.")
                    .frame(maxWidth: .infinity, minHeight: 100)
            } else {
                HStack(spacing: 18) {
                    legend("Total input", color: Theme.textMuted, dashed: true)
                    legend("Input not read from cache", color: Theme.accent)
                    Spacer()
                    Text(report.summary.hitRate.map { "\(($0 * 100).formatted(.number.precision(.fractionLength(1))))% cache hit" }
                        ?? (report.summary.reportedCalls == 0 ? "Cache reporting unavailable" : "No measured input tokens"))
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .monospacedDigit()
                }
                chart
                detail
                HStack(spacing: 16) {
                    Meta(text: report.summary.reportedCalls == 0 ? "Cached tokens unavailable"
                         : "\(MetricsFormat.compact(report.summary.cacheReadTokens)) tokens read from cache")
                    Meta(text: "Cache reported for \(report.summary.reportedCalls) of \(report.summary.calls) measured calls")
                }
                if report.truncated {
                    Meta(text: "Showing the latest \(report.points.count) calls. Totals cover all retained calls in this period.")
                }
                Meta(text: "Cache writes count as input not read from cache. Missing cache reports leave gaps. A shorter prompt can reflect context changes; it is not counted as a cache hit.")
            }
        }
    }

    private var chart: some View {
        Chart {
            ForEach(samples) { sample in
                let point = sample.point
                if let uncached = point.uncachedTokens {
                    AreaMark(
                        x: .value("Call", point.callIndex),
                        yStart: .value("New input", uncached),
                        yEnd: .value("Total input", point.promptTokens),
                        series: .value("Cache segment", sample.segment)
                    )
                    .foregroundStyle(Theme.accent.opacity(0.15))
                    .interpolationMethod(.linear)
                    LineMark(
                        x: .value("Call", point.callIndex),
                        y: .value("Tokens", uncached),
                        series: .value("Series", "uncached-\(sample.segment)")
                    )
                    .foregroundStyle(Theme.accent)
                    .lineStyle(StrokeStyle(lineWidth: 2.5))
                    .interpolationMethod(.linear)
                    if report.points.count <= 80 || point.id == report.points.last?.id {
                        PointMark(x: .value("Call", point.callIndex), y: .value("Tokens", uncached))
                            .foregroundStyle(Theme.accent)
                            .symbolSize(24)
                    }
                }
                LineMark(
                    x: .value("Call", point.callIndex),
                    y: .value("Tokens", point.promptTokens),
                    series: .value("Series", "total")
                )
                .foregroundStyle(Theme.textMuted)
                .lineStyle(StrokeStyle(lineWidth: 1.5, dash: [5, 4]))
                .interpolationMethod(.linear)
                if report.points.count == 1 || point.uncachedTokens == nil {
                    PointMark(x: .value("Call", point.callIndex), y: .value("Tokens", point.promptTokens))
                        .foregroundStyle(Theme.textMuted)
                        .symbolSize(20)
                }
            }
            if let selectedCall {
                RuleMark(x: .value("Call", selectedCall))
                    .foregroundStyle(Theme.textMuted.opacity(0.5))
            }
        }
        .chartLegend(.hidden)
        .chartXSelection(value: $selectedCall)
        .chartXScale(domain: callDomain, range: .plotDimension(padding: 6))
        .chartXAxisLabel("Model call in the selected period")
        .chartXAxis {
            AxisMarks(values: callTicks) { value in
                AxisGridLine().foregroundStyle(Theme.border)
                AxisValueLabel {
                    if let call = value.as(Int.self) { Text("\(call)") }
                }
            }
        }
        .chartYAxis {
            AxisMarks(position: .leading) { value in
                AxisGridLine().foregroundStyle(Theme.border)
                AxisValueLabel {
                    if let tokens = value.as(Int.self) { Text(MetricsFormat.compact(tokens)) }
                }
            }
        }
        .chartYScale(domain: .automatic(includesZero: true))
        .frame(height: 230)
        .accessibilityLabel("Total input and input not read from cache by model call")
    }

    private var detail: some View {
        let target = selectedCall ?? report.points.last?.callIndex ?? 0
        let point = report.points.min { abs($0.callIndex - target) < abs($1.callIndex - target) }
        return Group {
            if let point {
                Text("Call \(point.callIndex) · \(point.model) · \(MetricsFormat.compact(point.promptTokens)) input · "
                    + (point.cacheReadTokens.map { "\(MetricsFormat.compact($0)) cached" } ?? "cache not reported"))
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.textMuted)
                    .monospacedDigit()
            }
        }
    }

    private func legend(_ label: String, color: Color, dashed: Bool = false) -> some View {
        HStack(spacing: 6) {
            Path { path in path.move(to: .zero); path.addLine(to: CGPoint(x: 18, y: 0)) }
                .stroke(color, style: StrokeStyle(lineWidth: 2, dash: dashed ? [4, 3] : []))
                .frame(width: 18, height: 1)
            Text(label).font(.system(size: Theme.micro)).foregroundStyle(Theme.textMuted)
        }
    }
}

private struct CacheSample: Identifiable {
    let point: PromptCachePoint
    let segment: Int
    var id: String { point.id }
}
