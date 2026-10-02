import RushDinoCore
import SwiftUI

/// App-wide activity: KPI tiles over a grid of charts for the selected range.
struct MetricsView: View {
    @Bindable var store: AppStore
    @Environment(\.workspaceContentWidth) private var contentWidth

    private var primaryColumns: [GridItem] {
        Array(repeating: GridItem(.flexible(minimum: 0), spacing: 32), count: contentWidth < 660 ? 2 : 4)
    }
    private var minorColumns: [GridItem] {
        Array(repeating: GridItem(.flexible(minimum: 0), spacing: 24), count: contentWidth < 660 ? 2 : 5)
    }
    private let charts = [
        GridItem(.adaptive(minimum: 320), spacing: 16, alignment: .topLeading),
    ]

    private var compactSection: Bool { contentWidth < 700 }
    private var compactRange: Bool { contentWidth < 460 }

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.metricsError {
                ErrorBanner(message: error) { store.metricsError = nil }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    header
                        .padding(.bottom, 8)
                    if store.tokenAnalytics.section != .overview {
                        TokenAnalyticsPane(store: store)
                    } else if let report = store.metricsReport {
                        LazyVGrid(columns: primaryColumns, alignment: .leading, spacing: 20) {
                            ForEach(primaryKPIs(report), id: \.title) { MetricTile(kpi: $0) }
                        }
                        LazyVGrid(columns: minorColumns, alignment: .leading, spacing: 16) {
                            ForEach(minorKPIs(report.totals)) { MinorMetricTile(metric: $0) }
                        }
                        LazyVGrid(columns: charts, spacing: 16) {
                            MetricsCharts(report: report)
                        }
                        PromptCacheChartCard(store: store)
                        if let quality = report.toolQuality {
                            ToolQualityMetricsCard(quality: quality, store: store)
                        }
                        SubscriptionMetricsCard(subscriptions: report.subscriptions)
                        ServiceMetricsCard(services: report.services)
                    } else if store.metricsLoading {
                        DinoLoader()
                    }
                }
                .pagePadding()
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task {
            await store.loadMetricsReport()
            while !Task.isCancelled {
                do {
                    try await Task.sleep(for: .seconds(60))
                } catch {
                    return
                }
                guard !Task.isCancelled else { return }
                guard !store.metricsLoading else { continue }
                await store.loadMetricsReport()
            }
        }
    }

    private var header: some View {
        HStack(alignment: .center, spacing: 12) {
            if compactSection {
                MenuPicker("Section", selection: Binding(
                    get: { store.tokenAnalytics.section },
                    set: { store.selectMetricsSection($0) }
                ), options: TokenAnalytics.Section.allCases, title: \.rawValue)
                .controlSize(.small)
            } else {
                SegmentedControl("Section", selection: Binding(
                    get: { store.tokenAnalytics.section },
                    set: { store.selectMetricsSection($0) }
                ), title: \.rawValue)
                .fixedSize()
            }
            if store.metricsLoading, store.metricsReport != nil {
                ProgressView().controlSize(.mini)
            }
            Spacer()
            if compactRange {
                MenuPicker("Range", selection: Binding(
                    get: { store.metricsRange },
                    set: { store.selectMetricsRange($0) }
                ), options: MetricsRange.allCases, title: \.rawValue)
                .controlSize(.small)
            } else {
                SegmentedControl("Range", selection: Binding(
                    get: { store.metricsRange },
                    set: { store.selectMetricsRange($0) }
                ), title: \.label)
                .fixedSize()
            }
            Button {
                Task { await store.loadMetricsReport() }
            } label: {
                if store.metricsLoading {
                    ProgressView().controlSize(.mini)
                } else {
                    AppIcon(.refresh)
                }
            }
            .buttonStyle(.icon)
            .disabled(store.metricsLoading)
            .hoverHint("Refresh")
            .accessibilityLabel("Refresh metrics")
            .padding(6)
            .contentShape(Rectangle())
        }
    }

    private func primaryKPIs(_ report: MetricsResponse) -> [KPI] {
        let totals = report.totals
        let buckets = report.timeline
        return [
            KPI(
                title: "Tokens",
                value: MetricsFormat.compact(totals.totalTokens),
                detail: "\(MetricsFormat.compact(totals.promptTokens)) in · \(MetricsFormat.compact(totals.completionTokens)) out",
                tint: Theme.accent,
                trend: buckets.map { Double($0.promptTokens + $0.completionTokens) }
            ),
            KPI(
                title: "Est. cost",
                value: MetricsFormat.cost(totals.estimatedCostUsd),
                detail: totals.unpricedServiceRequests > 0
                    ? "\(totals.unpricedServiceRequests) API requests unpriced"
                    : "LLM + tools · before credits",
                tint: Theme.teal,
                trend: buckets.map(\.costUsd)
            ),
            KPI(
                title: "LLM calls",
                value: MetricsFormat.compact(totals.llmCalls),
                detail: "cache hit \(MetricsFormat.percent(totals.cacheReadTokens, of: totals.promptTokens))",
                tint: Theme.sky,
                trend: buckets.map { Double($0.llmCalls) }
            ),
            KPI(
                title: "Runs",
                value: MetricsFormat.compact(totals.runs),
                detail: "\(totals.failedRuns) failed",
                tint: Theme.amber,
                trend: buckets.map { Double($0.runs) }
            ),
        ]
    }

    private func minorKPIs(_ totals: MetricsTotals) -> [MinorMetric] {
        [
            MinorMetric(title: "Latency", value: MetricsFormat.duration(totals.avgLatencyMs),
                        detail: "first token \(MetricsFormat.duration(totals.avgTtftMs))"),
            MinorMetric(title: "Tool calls", value: MetricsFormat.compact(totals.toolCalls),
                        detail: "\(MetricsFormat.percent(totals.toolErrors, of: totals.toolCalls)) errors"),
            MinorMetric(title: "Conversations", value: MetricsFormat.compact(totals.conversations),
                        detail: "\(MetricsFormat.compact(totals.messages)) messages"),
            MinorMetric(title: "Plans", value: MetricsFormat.compact(totals.plans),
                        detail: "\(totals.cronRuns) automation runs"),
            MinorMetric(title: "Log errors", value: MetricsFormat.compact(totals.logErrors),
                        detail: "server runtime log"),
        ]
    }
}

struct KPI {
    let title: String
    let value: String
    let detail: String
    let tint: Color
    let trend: [Double]
}

private struct MinorMetric: Identifiable {
    let title: String
    let value: String
    let detail: String
    var id: String { title }
}

private struct MetricTile: View {
    let kpi: KPI

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(kpi.title)
                .font(.system(size: Theme.secondary, weight: .medium))
                .foregroundStyle(Theme.textMuted)
            Text(kpi.value)
                .font(.system(size: 28, weight: .semibold, design: .rounded))
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.6)
                .padding(.top, 3)
            Text(kpi.detail)
                .font(.system(size: Theme.micro, design: .monospaced))
                .foregroundStyle(Theme.textMuted)
                .lineLimit(1)
                .padding(.top, 1)
            if kpi.trend.count > 1 {
                MetricsSparkline(values: kpi.trend, color: kpi.tint)
                    .frame(height: 26)
                    .padding(.top, 7)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 2)
    }
}

private struct MinorMetricTile: View {
    let metric: MinorMetric

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(metric.title)
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
            Text(metric.value)
                .font(.system(size: 16, weight: .semibold))
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.75)
            Text(metric.detail)
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textSubtle)
                .lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct MetricsSparkline: View {
    let values: [Double]
    let color: Color

    var body: some View {
        GeometryReader { geometry in
            Path { path in
                guard let low = values.min(), let high = values.max() else { return }
                let spread = max(high - low, 1)
                for (index, value) in values.enumerated() {
                    let x = geometry.size.width * CGFloat(index) / CGFloat(max(values.count - 1, 1))
                    let y = geometry.size.height - 2 - (CGFloat(value - low) / CGFloat(spread)) * (geometry.size.height - 6)
                    let point = CGPoint(x: x, y: y)
                    if index == 0 { path.move(to: point) } else { path.addLine(to: point) }
                }
            }
            .stroke(color, style: StrokeStyle(lineWidth: 1.5, lineCap: .round, lineJoin: .round))
        }
        .accessibilityHidden(true)
    }
}

enum MetricsFormat {
    static func compact(_ value: Int) -> String {
        value.formatted(.number.notation(.compactName))
    }

    static func cost(_ value: Double) -> String {
        if value > 0 && value < 0.000001 { return "<$0.000001" }
        let digits = value > 0 && value < 0.0001 ? 6 : (value > 0 && value < 1 ? 4 : 2)
        return value.formatted(.currency(code: "USD").precision(.fractionLength(digits)))
    }

    static func duration(_ ms: Double?) -> String {
        guard let ms else { return "—" }
        return ms >= 1000
            ? (ms / 1000).formatted(.number.precision(.fractionLength(1))) + " s"
            : Int(ms.rounded()).formatted() + " ms"
    }

    static func percent(_ part: Int, of whole: Int) -> String {
        guard whole > 0 else { return "0%" }
        return (Double(part) / Double(whole)).formatted(.percent.precision(.fractionLength(0)))
    }
}
