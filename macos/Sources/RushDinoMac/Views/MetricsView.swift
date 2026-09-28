import RushDinoCore
import SwiftUI

/// App-wide activity: KPI tiles over a grid of charts for the selected range.
struct MetricsView: View {
    @Bindable var store: AppStore

    private let tiles = [
        GridItem(.flexible(minimum: 0), spacing: 12),
        GridItem(.flexible(minimum: 0), spacing: 12),
        GridItem(.flexible(minimum: 0), spacing: 12),
    ]
    private let charts = [
        GridItem(.flexible(minimum: 0), spacing: 16),
        GridItem(.flexible(minimum: 0), spacing: 16),
        GridItem(.flexible(minimum: 0), spacing: 16),
    ]

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.metricsError {
                ErrorBanner(message: error) { store.metricsError = nil }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    PageTitle(text: Destination.metrics.title)
                    header
                        .padding(.bottom, 8)
                    if store.tokenAnalytics.section != .overview {
                        TokenAnalyticsPane(store: store)
                    } else if let report = store.metricsReport {
                        LazyVGrid(columns: tiles, spacing: 12) {
                            ForEach(kpis(report.totals), id: \.title) { MetricTile(kpi: $0) }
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
                        ProgressView().controlSize(.small)
                    }
                }
                .pagePadding()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task { await store.loadMetricsReport() }
    }

    private var header: some View {
        HStack(alignment: .center, spacing: 12) {
            SegmentedControl("Section", selection: Binding(
                get: { store.tokenAnalytics.section },
                set: { store.selectMetricsSection($0) }
            ), title: \.rawValue)
            .fixedSize()
            if store.metricsLoading, store.metricsReport != nil {
                ProgressView().controlSize(.mini)
            }
            Spacer()
            SegmentedControl("Range", selection: Binding(
                get: { store.metricsRange },
                set: { store.selectMetricsRange($0) }
            ), title: \.label)
            .fixedSize()
            Button {
                Task { await store.loadMetricsReport() }
            } label: {
                if store.metricsLoading {
                    ProgressView().controlSize(.mini)
                } else {
                    Image(systemName: "arrow.clockwise")
                }
            }
            .buttonStyle(.icon)
            .disabled(store.metricsLoading)
            .hoverHint("Refresh")
            .padding(6)
            .contentShape(Rectangle())
        }
    }

    private func kpis(_ totals: MetricsTotals) -> [KPI] {
        [
            KPI(
                title: "Tokens",
                value: MetricsFormat.compact(totals.totalTokens),
                detail: "\(MetricsFormat.compact(totals.promptTokens)) in · \(MetricsFormat.compact(totals.completionTokens)) out",
                symbol: "text.word.spacing",
                tint: Theme.textMuted
            ),
            KPI(
                title: "Est. cost",
                value: MetricsFormat.cost(totals.estimatedCostUsd),
                detail: totals.unpricedServiceRequests > 0
                    ? "\(totals.unpricedServiceRequests) API requests unpriced"
                    : "LLM + tools · before credits",
                symbol: "dollarsign.circle",
                tint: Theme.attention
            ),
            KPI(
                title: "LLM calls",
                value: MetricsFormat.compact(totals.llmCalls),
                detail: "cache hit \(MetricsFormat.percent(totals.cacheReadTokens, of: totals.promptTokens))",
                symbol: "cpu",
                tint: Theme.textMuted
            ),
            KPI(
                title: "Latency",
                value: MetricsFormat.duration(totals.avgLatencyMs),
                detail: "first token \(MetricsFormat.duration(totals.avgTtftMs))",
                symbol: "timer",
                tint: Theme.textMuted
            ),
            KPI(
                title: "Runs",
                value: MetricsFormat.compact(totals.runs),
                detail: "\(totals.failedRuns) failed",
                symbol: "play.circle",
                tint: totals.failedRuns > 0 ? Theme.danger : Theme.success
            ),
            KPI(
                title: "Tool calls",
                value: MetricsFormat.compact(totals.toolCalls),
                detail: "\(MetricsFormat.percent(totals.toolErrors, of: totals.toolCalls)) errors",
                symbol: "wrench.and.screwdriver",
                tint: totals.toolErrors > 0 ? Theme.attention : Theme.success
            ),
            KPI(
                title: "Conversations",
                value: MetricsFormat.compact(totals.conversations),
                detail: "\(MetricsFormat.compact(totals.messages)) messages",
                symbol: "bubble.left.and.bubble.right",
                tint: Theme.text
            ),
            KPI(
                title: "Plans",
                value: MetricsFormat.compact(totals.plans),
                detail: "\(totals.cronRuns) automation runs",
                symbol: "arrow.triangle.branch",
                tint: Theme.text
            ),
            KPI(
                title: "Log errors",
                value: MetricsFormat.compact(totals.logErrors),
                detail: "server runtime log",
                symbol: "exclamationmark.triangle",
                tint: totals.logErrors > 0 ? Theme.danger : Theme.textMuted
            ),
        ]
    }
}

struct KPI {
    let title: String
    let value: String
    let detail: String
    let symbol: String
    let tint: Color
}

private struct MetricTile: View {
    let kpi: KPI

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Image(systemName: kpi.symbol)
                    .font(.system(size: Theme.micro, weight: .semibold))
                    .foregroundStyle(kpi.tint)
                SectionTitle(text: kpi.title, size: .panel)
            }
            Text(kpi.value)
                .font(.system(size: 24, weight: .semibold, design: .rounded))
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.6)
            Meta(text: kpi.detail).lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(14)
        .card(fill: Theme.surface)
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
