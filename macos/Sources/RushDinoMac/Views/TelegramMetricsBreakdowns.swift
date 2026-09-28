import RushDinoCore
import SwiftUI

struct TelegramMetricsBacklogCard: View {
    let totals: ChannelMetricsTotals

    private var items: [(String, Int)] {
        [
            ("Pending replies", totals.pendingReplies),
            ("Retrying replies", totals.retryingReplies),
            ("Working or queued", totals.runningRuns),
            ("Awaiting approval", totals.awaitingApproval),
            ("Awaiting input", totals.awaitingInput),
        ]
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .firstTextBaseline) {
                SectionTitle(text: "Current backlog")
                Spacer()
                Meta(text: "Current queue · independent of range")
            }
            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: 10) {
                ForEach(items, id: \.0) { label, count in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(count, format: .number)
                            .font(.system(size: 20, weight: .semibold, design: .rounded))
                            .monospacedDigit()
                        Meta(text: label)
                            .lineLimit(1)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .padding(16)
        .card(fill: Theme.surface)
    }
}

struct TelegramMetricsReliabilityCard: View {
    let totals: ChannelMetricsTotals

    var body: some View {
        TelegramMetricsRowsCard(title: "Reply outcomes") {
            TelegramMetricsValueRow(label: "Direct replies", value: totals.directReplies)
            TelegramMetricsValueRow(label: "Proactive replies", value: totals.proactiveReplies)
            TelegramMetricsValueRow(label: "Silent turns", value: totals.silentTurns)
            TelegramMetricsValueRow(label: "Cooldown skips", value: totals.cooldownSkips)
            TelegramMetricsValueRow(label: "Mentions-only skips", value: totals.mentionsOnlySkips)
            TelegramMetricsValueRow(label: "Failed runs", value: totals.failedRuns, valueColor: totals.failedRuns > 0 ? Theme.danger : Theme.text)
            TelegramMetricsValueRow(label: "Cancelled replies", value: totals.cancelledReplies)
        }
    }
}

struct TelegramMetricsParticipationCard: View {
    let totals: ChannelMetricsTotals

    var body: some View {
        TelegramMetricsRowsCard(title: "Participation") {
            TelegramMetricsValueRow(label: "Active conversations", value: totals.activeConversations)
            TelegramMetricsValueRow(label: "Active participants", value: totals.activeParticipants)
            TelegramMetricsValueRow(label: "Accepted messages", value: totals.receivedMessages)
            TelegramMetricsValueRow(label: "Logical replies sent", value: totals.replies)
        }
    }
}

struct TelegramMetricsModelsCard: View {
    let models: [ChannelModelMetrics]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: "Model usage", count: models.count)
            if models.isEmpty {
                Meta(text: "No recorded model usage in this range.")
                    .frame(maxWidth: .infinity, minHeight: 60, alignment: .center)
            } else {
                ForEach(models) { model in
                    VStack(alignment: .leading, spacing: 5) {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(model.model)
                                    .font(.system(size: Theme.secondary, weight: .medium))
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                Meta(text: model.provider)
                            }
                            Spacer(minLength: 8)
                            Text(model.estimatedCostUsd.map(MetricsFormat.cost) ?? "Unavailable")
                                .font(.system(size: Theme.secondary, weight: .semibold))
                                .monospacedDigit()
                        }
                        Meta(text: "\(MetricsFormat.compact(model.calls)) calls · \(MetricsFormat.compact(model.totalTokens)) tokens · \(MetricsFormat.compact(model.promptTokens)) in / \(MetricsFormat.compact(model.completionTokens)) out")
                            .lineLimit(1)
                        if model.unpricedCalls > 0 || model.subscriptionCalls > 0 {
                            Meta(text: costDetail(unpriced: model.unpricedCalls, subscription: model.subscriptionCalls))
                                .lineLimit(1)
                        }
                    }
                    .padding(.vertical, 5)
                    if model.id != models.last?.id {
                        Rectangle().fill(Theme.border).frame(height: 1)
                    }
                }
            }
        }
        .padding(16)
        .card(fill: Theme.surface)
    }
}

struct TelegramMetricsConversationsCard: View {
    let conversations: [ChannelConversationMetrics]
    @Binding var selectedID: String?
    let openHistory: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .firstTextBaseline) {
                SectionTitle(text: "Conversations", count: conversations.count)
                Spacer()
                Meta(text: "Select a row to filter")
            }

            if conversations.isEmpty {
                Meta(text: "No Telegram conversations have activity in this range.")
                    .frame(maxWidth: .infinity, minHeight: 48, alignment: .center)
            } else {
                ForEach(conversations) { conversation in
                    HStack(spacing: 10) {
                        Button {
                            selectedID = selectedID == conversation.id ? nil : conversation.id
                        } label: {
                            HStack(spacing: 10) {
                                Image(systemName: selectedID == conversation.id ? "line.3.horizontal.decrease.circle.fill" : "bubble.left.and.bubble.right")
                                    .foregroundStyle(selectedID == conversation.id ? Theme.accent : Theme.textMuted)
                                    .frame(width: 18)
                                VStack(alignment: .leading, spacing: 3) {
                                    Text(conversation.title)
                                        .font(.system(size: Theme.secondary, weight: .medium))
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                    Meta(text: "\(kindLabel(conversation.kind)) · \(conversation.totals.receivedMessages) received · \(conversation.totals.replies) replies\(conversation.totals.failedRuns > 0 ? " · \(conversation.totals.failedRuns) failed" : "")")
                                        .lineLimit(1)
                                    Meta(text: "Est. \(costSummary(conversation.totals)) · avg \(MetricsFormat.duration(conversation.totals.avgResponseMs))")
                                        .lineLimit(2)
                                }
                                Spacer(minLength: 8)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .help("Filter metrics to this conversation")

                        if conversation.totals.failedRuns > 0 || conversation.lastError?.isEmpty == false {
                            Image(systemName: "exclamationmark.triangle.fill")
                                .foregroundStyle(Theme.danger)
                                .help(conversation.lastError.flatMap { $0.isEmpty ? nil : $0 }
                                    ?? "\(conversation.totals.failedRuns) failed requests in this range")
                        }
                        Button {
                            openHistory(conversation.id)
                        } label: {
                            Image(systemName: "arrow.up.right")
                        }
                        .buttonStyle(.icon)
                        .help("Open conversation history")
                    }
                    .padding(.vertical, 5)
                    if conversation.id != conversations.last?.id {
                        Rectangle().fill(Theme.border).frame(height: 1)
                    }
                }
            }
        }
        .padding(16)
        .card(fill: Theme.surface)
    }

    private func kindLabel(_ kind: String) -> String {
        switch kind {
        case "private": "Private"
        case "group": "Group"
        case "topic": "Topic"
        default: kind.capitalized
        }
    }

    private func costSummary(_ totals: ChannelMetricsTotals) -> String {
        let unknown = [
            totals.unpricedCalls > 0 ? "\(totals.unpricedCalls) unpriced" : nil,
            totals.subscriptionCalls > 0 ? "\(totals.subscriptionCalls) subscription billed" : nil,
        ].compactMap { $0 }.joined(separator: ", ")
        if let cost = totals.estimatedCostUsd {
            return unknown.isEmpty ? MetricsFormat.cost(cost) : "\(MetricsFormat.cost(cost)) partial · \(unknown)"
        }
        return unknown.isEmpty ? "unavailable" : "unavailable · \(unknown)"
    }
}

struct TelegramMetricsRowsCard<Content: View>: View {
    let title: String
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: title)
            VStack(spacing: 8) { content }
        }
        .padding(16)
        .card(fill: Theme.surface)
    }
}

struct TelegramMetricsValueRow: View {
    let label: String
    let value: Int
    var valueColor: Color = Theme.text

    var body: some View {
        HStack {
            Text(label)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
            Spacer()
            Text(value, format: .number)
                .font(.system(size: Theme.secondary, weight: .medium))
                .monospacedDigit()
                .foregroundStyle(valueColor)
        }
    }
}

private func costDetail(unpriced: Int, subscription: Int) -> String {
    [
        unpriced > 0 ? "\(unpriced) unpriced" : nil,
        subscription > 0 ? "\(subscription) subscription billed" : nil,
    ].compactMap { $0 }.joined(separator: " · ")
}
