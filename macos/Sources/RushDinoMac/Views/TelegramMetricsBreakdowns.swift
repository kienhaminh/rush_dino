import RushDinoCore
import SwiftUI

/// What the bot did with each message it received.
struct ReplyOutcomesSection: View {
    let totals: ChannelMetricsTotals

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: "Reply outcomes")
            LabelValueRow(label: "Direct replies", value: totals.directReplies.formatted())
            LabelValueRow(label: "Proactive replies", value: totals.proactiveReplies.formatted())
            LabelValueRow(label: "Silent turns", value: totals.silentTurns.formatted())
            LabelValueRow(label: "Cooldown skips", value: totals.cooldownSkips.formatted())
            LabelValueRow(label: "Mentions-only skips", value: totals.mentionsOnlySkips.formatted())
            LabelValueRow(label: "Failed runs", value: totals.failedRuns.formatted(), tone: totals.failedRuns > 0 ? .danger : nil)
            LabelValueRow(label: "Cancelled replies", value: totals.cancelledReplies.formatted())
        }
    }
}

/// Connection times, then the queue that is waiting right now.
struct ChannelStatusSection: View {
    let connection: ChannelConnectionMetrics
    let totals: ChannelMetricsTotals
    let conversationFiltered: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(title: "Channel status")
            LabelValueRow(label: "Last received", value: TelegramMetricsDate.display(connection.lastReceivedAt))
            LabelValueRow(label: "Last sent", value: TelegramMetricsDate.display(connection.lastSentAt))
            LabelValueRow(label: "Disconnects", value: connection.disconnects.formatted())
            if let lastError = connection.lastError, !lastError.isEmpty {
                RowNote(text: lastError, tone: .danger).textSelection(.enabled)
            }
            if conversationFiltered {
                RowNote(text: "Last message times are scoped to the selected conversation; connection state is channel-wide.")
            }
            SectionHeading(title: "Current backlog", caption: "independent of range", topPadding: 24)
            LabelValueRow(label: "Pending replies", value: totals.pendingReplies.formatted())
            LabelValueRow(label: "Retrying replies", value: totals.retryingReplies.formatted())
            LabelValueRow(label: "Working or queued", value: totals.runningRuns.formatted())
            LabelValueRow(label: "Awaiting approval", value: totals.awaitingApproval.formatted(), tone: totals.awaitingApproval > 0 ? .attention : nil)
            LabelValueRow(label: "Awaiting input", value: totals.awaitingInput.formatted(), tone: totals.awaitingInput > 0 ? .attention : nil)
        }
    }
}

/// Every conversation with activity in the range; a row filters the page, Open shows its history.
struct TelegramConversationsTable: View {
    let conversations: [ChannelConversationMetrics]
    @Binding var selectedID: String?
    let openHistory: (String) -> Void

    private static let numberWidths: [CGFloat] = [84, 84, 104, 88]

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionHeading(
                title: "Conversations",
                caption: selectedID == nil ? "Select a row to filter" : "Select the row again to clear the filter"
            )
            if conversations.isEmpty {
                RowNote(text: "No Telegram conversations have activity in this range.")
            } else {
                header
                ForEach(conversations) { conversation in
                    Rectangle().fill(Theme.border).frame(height: 1).padding(.horizontal, -8)
                    row(conversation)
                }
            }
        }
    }

    private var header: some View {
        HStack(spacing: 12) {
            Text("Conversation").frame(maxWidth: .infinity, alignment: .leading)
            ForEach(Array(["Received", "Replies", "Avg response", "Est. cost"].enumerated()), id: \.offset) { index, title in
                Text(title).frame(width: Self.numberWidths[index], alignment: .trailing)
            }
            Color.clear.frame(width: 56, height: 1)
        }
        .font(.system(size: 11.5))
        .foregroundStyle(Theme.textSubtle)
        .frame(height: 26)
    }

    private func row(_ conversation: ChannelConversationMetrics) -> some View {
        let selected = selectedID == conversation.id
        let totals = conversation.totals
        return HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 1) {
                Text(conversation.title)
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .lineLimit(1)
                    .truncationMode(.middle)
                HStack(spacing: 0) {
                    Text("\(kindLabel(conversation.kind)) · \(totals.activeParticipants) \(totals.activeParticipants == 1 ? "participant" : "participants")")
                    if totals.failedRuns > 0 {
                        Text(" · \(totals.failedRuns) failed").foregroundStyle(Theme.danger)
                    }
                }
                .font(.system(size: 12))
                .foregroundStyle(Theme.textSubtle)
                .lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            number(totals.receivedMessages.formatted(), 0)
            number(totals.replies.formatted(), 1)
            number(MetricsFormat.duration(totals.avgResponseMs), 2)
            number(totals.estimatedCostUsd.map(MetricsFormat.cost) ?? "—", 3)
            Button("Open") { openHistory(conversation.id) }
                .buttonStyle(.settings(.link))
                .frame(width: 56, alignment: .trailing)
        }
        .padding(.horizontal, 8)
        .frame(minHeight: 54)
        .background(selected ? Theme.hover : .clear, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        .padding(.horizontal, -8)
        .contentShape(Rectangle())
        .onTapGesture { selectedID = selected ? nil : conversation.id }
        .help("Filter metrics to this conversation")
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
    }

    private func number(_ text: String, _ column: Int) -> some View {
        Text(text)
            .font(.system(size: Theme.secondary))
            .monospacedDigit()
            .frame(width: Self.numberWidths[column], alignment: .trailing)
    }

    private func kindLabel(_ kind: String) -> String {
        switch kind {
        case "private": "Private chat"
        case "group": "Group"
        case "topic": "Group topic"
        default: kind.capitalized
        }
    }
}
