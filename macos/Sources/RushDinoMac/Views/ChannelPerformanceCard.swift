import RushDinoCore
import SwiftUI

struct ChannelTimingCard: View {
    let totals: ChannelMetricsTotals

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: "Response timing")
            timing("Average response", totals.avgResponseMs)
            timing("95% of replies within", totals.p95ResponseMs)
            Rectangle().fill(Theme.border).frame(height: 1)
            timing("Waiting to start", totals.avgQueueMs)
            timing("Processing", totals.avgProcessingMs)
            timing("Sending", totals.avgDeliveryMs)
            Meta(text: "Measured from receipt to the final sent chunk. Older replies may have no timing data.")
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(16)
        .card(fill: Theme.surface)
    }

    private func timing(_ label: String, _ milliseconds: Double?) -> some View {
        HStack {
            Text(label)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
            Spacer(minLength: 8)
            Text(MetricsFormat.duration(milliseconds))
                .font(.system(size: Theme.secondary, weight: .medium))
                .monospacedDigit()
        }
    }
}

struct ChannelUsageCard: View {
    let totals: ChannelMetricsTotals

    var body: some View {
        TelegramMetricsRowsCard(title: "Recorded model usage") {
            TelegramMetricsValueRow(label: "Model calls", value: totals.llmCalls)
            TelegramMetricsValueRow(label: "Input tokens", value: totals.promptTokens)
            TelegramMetricsValueRow(label: "Output tokens", value: totals.completionTokens)
            TelegramMetricsValueRow(label: "Cached input tokens", value: totals.cacheReadTokens)
            HStack {
                Text("Cache share")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                Spacer(minLength: 8)
                Text(MetricsFormat.percent(totals.cacheReadTokens, of: totals.promptTokens))
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .monospacedDigit()
            }
            Rectangle().fill(Theme.border).frame(height: 1)
            TelegramMetricsValueRow(label: "Calls without pricing", value: totals.unpricedCalls)
            TelegramMetricsValueRow(label: "Subscription calls", value: totals.subscriptionCalls)
        }
    }
}
