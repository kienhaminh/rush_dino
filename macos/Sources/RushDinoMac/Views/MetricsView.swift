import RushDinoCore
import SwiftUI

/// App-wide activity for the selected range, and the token analytics tabs.
struct MetricsView: View {
    @Bindable var store: AppStore

    var body: some View {
        VStack(spacing: 0) {
            if let error = store.metricsError {
                ErrorBanner(message: error) { store.metricsError = nil }
            }
            controlBar
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if store.tokenAnalytics.section != .overview {
                        TokenAnalyticsPane(store: store)
                    } else if let report = store.metricsReport {
                        overview(report)
                    } else if store.metricsLoading {
                        DinoLoader()
                    }
                }
                .padding(.horizontal, 24)
                .padding(.top, 12)
                .padding(.bottom, 40)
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
                guard !Task.isCancelled, !store.metricsLoading else { continue }
                await store.loadMetricsReport()
            }
        }
    }

    private var controlBar: some View {
        HStack(spacing: 10) {
            OpsTabs(label: "Section", selection: Binding(
                get: { store.tokenAnalytics.section },
                set: { store.selectMetricsSection($0) }
            ), options: TokenAnalytics.Section.allCases, title: \.rawValue)
            Spacer(minLength: 8)
            if store.tokenAnalytics.section == .epochs {
                Text("All history").font(.system(size: 12)).foregroundStyle(Theme.textSubtle)
            } else {
                SegmentedControl("Range", selection: Binding(
                    get: { store.metricsRange },
                    set: { store.selectMetricsRange($0) }
                ), title: \.label)
                .controlSize(.small)
                .fixedSize()
            }
            Button {
                Task { await store.loadMetricsReport() }
            } label: {
                if store.metricsLoading {
                    ProgressView().controlSize(.small)
                } else {
                    Image(systemName: "arrow.clockwise")
                }
            }
            .buttonStyle(.icon)
            .disabled(store.metricsLoading)
            .hoverHint("Refresh")
        }
        .padding(.horizontal, 24)
        .padding(.top, 2)
        .padding(.bottom, 6)
    }

    private func overview(_ report: MetricsResponse) -> some View {
        let totals = report.totals
        let timeline = report.timeline
        return VStack(alignment: .leading, spacing: 0) {
            Columns(spacing: 36) {
                HeadlineStat(
                    label: "Tokens", value: MetricsFormat.compact(totals.totalTokens),
                    caption: "\(MetricsFormat.compact(totals.promptTokens)) in · \(MetricsFormat.compact(totals.completionTokens)) out",
                    spark: timeline.map { Double($0.promptTokens + $0.completionTokens) }, sparkColor: Theme.Series.indigo
                )
                HeadlineStat(
                    label: "Est. cost", value: MetricsFormat.cost(totals.estimatedCostUsd),
                    caption: totals.unpricedServiceRequests > 0
                        ? "\(totals.unpricedServiceRequests) API requests unpriced"
                        : "LLM + tools",
                    spark: timeline.map(\.costUsd), sparkColor: Theme.Series.teal
                )
                HeadlineStat(
                    label: "LLM calls", value: MetricsFormat.compact(totals.llmCalls),
                    caption: "cache hit \(MetricsFormat.percent(totals.cacheReadTokens, of: totals.promptTokens))",
                    spark: timeline.map { Double($0.llmCalls) }, sparkColor: Theme.Series.sky
                )
                HeadlineStat(
                    label: "Runs", value: MetricsFormat.compact(totals.runs), caption: "\(totals.failedRuns) failed",
                    spark: timeline.map { Double($0.runs) }, sparkColor: Theme.Series.amber
                )
            }
            .padding(.bottom, 4)

            Columns(spacing: 36) {
                MinorStat(
                    label: "Latency", value: MetricsFormat.duration(totals.avgLatencyMs),
                    note: "first token \(MetricsFormat.duration(totals.avgTtftMs))"
                )
                MinorStat(
                    label: "Tool calls", value: MetricsFormat.compact(totals.toolCalls),
                    note: "\(MetricsFormat.percent(totals.toolErrors, of: totals.toolCalls)) errors"
                )
                MinorStat(
                    label: "Conversations", value: MetricsFormat.compact(totals.conversations),
                    note: "\(MetricsFormat.compact(totals.messages)) messages"
                )
                MinorStat(label: "Workflows", value: MetricsFormat.compact(totals.workflows), note: "\(totals.cronRuns) automation runs")
                MinorStat(
                    label: "Log errors", value: MetricsFormat.compact(totals.logErrors), note: "server log",
                    tone: totals.logErrors > 0 ? .danger : nil
                )
            }
            .padding(.top, 20)
            .padding(.bottom, 28)

            WeightedColumns(weights: [1.55, 1], spacing: 28) {
                TokenUsageChart(report: report)
                LatencyChart(report: report)
            }

            Columns(spacing: 40) {
                TopToolsList(tools: report.tools)
                TokensByModelList(models: report.models)
                StateCountsColumn(blocks: [
                    ("Runs by state", report.runStates),
                    ("Workflows by state", report.workflowStates),
                    ("Automation runs", report.cronStatuses),
                    ("Server log levels", report.logLevels),
                ])
            }
            .padding(.top, 30)

            VStack(alignment: .leading, spacing: 30) {
                PromptCacheChartCard(store: store)
                if let quality = report.toolQuality {
                    ToolQualityMetricsCard(quality: quality, store: store)
                }
                SubscriptionMetricsCard(subscriptions: report.subscriptions)
                ServiceMetricsCard(services: report.services)
            }
            .padding(.top, 36)
        }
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

    /// A 0–1 rate as a whole percentage, or "—" when unknown.
    static func rate(_ value: Double?) -> String {
        value.map { $0.formatted(.percent.precision(.fractionLength(0))) } ?? "—"
    }

    static func percent(_ part: Int, of whole: Int) -> String {
        guard whole > 0 else { return "0%" }
        return (Double(part) / Double(whole)).formatted(.percent.precision(.fractionLength(0)))
    }
}
