import RushDinoCore
import SwiftUI

struct SubscriptionMetricsCard: View {
    let subscriptions: [SubscriptionMetrics]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: "Subscription quota", size: .panel)
            Meta(text: "The server refreshes quota about once a minute while running, independent of the selected date range.")
            if subscriptions.isEmpty {
                Meta(text: "Add a ChatGPT/Codex or Claude OAuth profile to track subscription quota.")
            }
            ForEach(subscriptions) { subscription in
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text(subscription.profileName)
                            .font(.system(size: Theme.secondary, weight: .medium))
                        Spacer()
                        Meta(text: subscription.planType?.capitalized ?? subscription.provider.capitalized)
                    }
                    if subscription.status == "disconnected" {
                        Meta(text: "Connect this profile to check quota.")
                    } else if subscription.status == "unavailable" {
                        VStack(alignment: .leading, spacing: 3) {
                            Meta(text: subscription.error ?? "Quota is being checked or is unavailable.")
                            if requiresReconnect(subscription) {
                                Meta(text: "Reconnect this profile in Settings to refresh quota.")
                            }
                        }
                    }
                    if subscription.status == "stale" {
                        VStack(alignment: .leading, spacing: 3) {
                            Meta(text: "Last known quota · \(subscription.error ?? "Refresh unavailable")")
                            if requiresReconnect(subscription) {
                                Meta(text: "Reconnect this profile in Settings to refresh quota.")
                            }
                        }
                    }
                    ForEach(subscription.windows) { window in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(window.label).font(.system(size: Theme.secondary))
                                Spacer()
                                Text("\(window.remainingPercent, specifier: "%.1f")% remaining")
                                    .font(.system(size: Theme.secondary)).monospacedDigit()
                            }
                            ProgressView(value: window.usedPercent, total: 100)
                            if let reset = date(window.resetsAt) {
                                if reset <= Date() {
                                    Meta(text: "Reset time passed · awaiting updated quota")
                                } else {
                                    Text("Resets \(reset, format: .dateTime.month().day().hour().minute())")
                                        .font(.system(size: Theme.micro)).foregroundStyle(Theme.textMuted)
                                }
                            }
                        }
                    }
                    if let observed = date(subscription.observedAt) {
                        Text("Last updated \(observed, format: .dateTime.month(.abbreviated).day().year().hour().minute().second())")
                            .font(.system(size: Theme.micro)).foregroundStyle(Theme.textMuted)
                    }
                }
                .padding(.vertical, 6)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(14)
        .card(fill: Theme.surface)
    }

    private func date(_ value: String?) -> Date? {
        guard let value else { return nil }
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter.date(from: value) ?? ISO8601DateFormatter().date(from: value)
    }

    private func requiresReconnect(_ subscription: SubscriptionMetrics) -> Bool {
        guard let error = subscription.error else { return false }
        return ["status 401", "http 401", "401 unauthorized"].contains {
            error.localizedCaseInsensitiveContains($0)
        }
    }
}
