import RushDinoCore
import SwiftUI

/// Average and p95 response, then how a reply's time splits into waiting, processing and sending.
struct ChannelTimingSection: View {
    let totals: ChannelMetricsTotals

    private var stages: [(label: String, ms: Double?, color: Color)] {
        [
            ("Waiting to start", totals.avgQueueMs, Theme.Series.sky),
            ("Processing", totals.avgProcessingMs, Theme.Series.teal),
            ("Sending", totals.avgDeliveryMs, Theme.Series.indigo),
        ]
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: "Response timing")
            LabelValueRow(label: "Average response", value: MetricsFormat.duration(totals.avgResponseMs))
            LabelValueRow(label: "95% of replies within", value: MetricsFormat.duration(totals.p95ResponseMs))
            stageBar
            ForEach(stages, id: \.label) { stage in
                LabelValueRow(label: stage.label, value: MetricsFormat.duration(stage.ms), swatch: stage.color)
            }
            Text("Measured from receipt to the final sent chunk. Older replies may have no timing data.")
                .font(.system(size: 12))
                .foregroundStyle(Theme.textSubtle)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 10)
        }
    }

    private var stageBar: some View {
        let total = stages.reduce(0) { $0 + ($1.ms ?? 0) }
        return GeometryReader { geometry in
            HStack(spacing: 2) {
                ForEach(stages, id: \.label) { stage in
                    Capsule()
                        .fill(stage.color)
                        .frame(width: total > 0 ? max((geometry.size.width - 4) * (stage.ms ?? 0) / total, 2) : 0)
                }
            }
        }
        .frame(height: 6)
        .padding(.vertical, 12)
        .accessibilityHidden(true)
    }
}

/// Recorded model calls and tokens, then each model's cost and share.
struct ChannelUsageSection: View {
    let totals: ChannelMetricsTotals
    let models: [ChannelModelMetrics]

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: "Recorded model usage")
            LabelValueRow(label: "Model calls", value: totals.llmCalls.formatted())
            LabelValueRow(label: "Input tokens", value: MetricsFormat.compact(totals.promptTokens))
            LabelValueRow(label: "Output tokens", value: MetricsFormat.compact(totals.completionTokens))
            LabelValueRow(label: "Cached input tokens", value: MetricsFormat.compact(totals.cacheReadTokens))
            LabelValueRow(label: "Cache share", value: MetricsFormat.percent(totals.cacheReadTokens, of: totals.promptTokens))
            LabelValueRow(label: "Calls without pricing", value: totals.unpricedCalls.formatted())
            LabelValueRow(label: "Subscription calls", value: totals.subscriptionCalls.formatted())
            SectionHeading(title: "Models", caption: "\(models.count) \(models.count == 1 ? "model" : "models")", topPadding: 24)
            if models.isEmpty {
                RowNote(text: "No recorded model usage in this range.")
            }
            ForEach(models) { model in
                LabelValueRow(label: "\(model.provider) · \(model.model)", value: model.estimatedCostUsd.map(MetricsFormat.cost) ?? "Unavailable")
                RowNote(text: modelNote(model))
            }
        }
    }

    private func modelNote(_ model: ChannelModelMetrics) -> String {
        var parts = [
            "\(MetricsFormat.compact(model.calls)) calls",
            "\(MetricsFormat.compact(model.totalTokens)) tokens",
            "\(MetricsFormat.compact(model.promptTokens)) in / \(MetricsFormat.compact(model.completionTokens)) out",
        ]
        if model.unpricedCalls > 0 { parts.append("\(model.unpricedCalls) unpriced") }
        if model.subscriptionCalls > 0 { parts.append("\(model.subscriptionCalls) subscription billed") }
        return parts.joined(separator: " · ")
    }
}
