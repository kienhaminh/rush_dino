import RushDinoCore
import SwiftUI

enum TelegramChannelSection: String, CaseIterable, Hashable {
    case overview = "Overview"
    case connection = "Connection"
}

struct TelegramChannelView: View {
    @Bindable var store: AppStore

    @Environment(\.telegramMetricsFixture) private var metricsFixture
    @Environment(\.telegramChannelPreviewSection) private var previewSection
    @State private var section: TelegramChannelSection = .overview
    @State private var range: MetricsRange = .day
    @State private var selectedConversationID: String?
    @State private var report: ChannelMetricsResponse?
    @State private var reportQuery: TelegramMetricsQuery?
    @State private var metricsError: String?
    @State private var historyError: String?
    @State private var metricsLoading = true
    @State private var refreshGeneration = 0
    @State private var activeRequestID: UUID?
    @State private var didApplyPreviewSection = false
    @State private var metricColumnCount = 3
    @Environment(\.workspaceContentWidth) private var contentWidth
    private var narrow: Bool { contentWidth < 684 }

    private var timezoneOffsetMinutes: Int { TimeZone.current.secondsFromGMT() / 60 }
    private var currentQuery: TelegramMetricsQuery {
        TelegramMetricsQuery(range: range, conversationID: selectedConversationID, tzOffsetMinutes: timezoneOffsetMinutes)
    }

    var body: some View {
        let query = currentQuery
        let loadKey = TelegramMetricsLoadKey(
            query: query,
            refreshGeneration: refreshGeneration,
            booted: store.booted,
            section: section
        )

        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading, spacing: 8) {
                    PageTitle(text: "Telegram")
                    Text("See how your Telegram bot is responding, then manage its connection and access.")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }

                SegmentedControl("Telegram section", selection: $section, title: \.rawValue)
                    .fixedSize()

                if let error = store.settingsError {
                    ErrorBanner(message: error) { store.dismissSettingsError() }
                }
                if let metricsError {
                    ErrorBanner(message: metricsError) {
                        self.metricsError = nil
                        refreshGeneration &+= 1
                    }
                }

                if section == .overview {
                    overview(query: query)
                } else {
                    connection
                }
            }
            .frame(maxWidth: 960, alignment: .leading)
            .pagePadding()
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .task(id: loadKey) {
            guard loadKey.section == .overview, metricsFixture == nil else { return }
            await loadMetrics(for: loadKey)
        }
        .task(id: section) {
            guard section == .overview, metricsFixture == nil else { return }
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(15)) } catch { return }
                guard !Task.isCancelled, !metricsLoading else { continue }
                refreshGeneration &+= 1
            }
        }
        .task(id: store.booted) {
            await store.reloadSettings()
            await store.reloadConversations()
        }
        .onAppear {
            guard !didApplyPreviewSection else { return }
            didApplyPreviewSection = true
            if let previewSection { section = previewSection }
        }
        .enableHotReload()
    }

    private func overview(query: TelegramMetricsQuery) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            (narrow ? AnyLayout(VStackLayout(alignment: .leading, spacing: 12)) : AnyLayout(HStackLayout(spacing: 10))) {
                SegmentedControl("Metrics range", selection: $range, title: \.rawValue)
                    .controlSize(.small)
                    .fixedSize()
                HStack(spacing: 10) {
                    Spacer(minLength: 0)
                    MenuPicker(
                        "Conversation filter",
                        selection: $selectedConversationID,
                        options: conversationFilterOptions(report: displayedReport),
                        title: { conversationTitle($0, report: displayedReport) }
                    )
                    .controlSize(.small)
                    Button {
                        refreshGeneration &+= 1
                    } label: {
                        if metricsLoading && metricsFixture == nil {
                            ProgressView().controlSize(.mini)
                        } else {
                            AppIcon(.refresh)
                        }
                    }
                    .buttonStyle(.icon)
                    .disabled(metricsLoading && metricsFixture == nil)
                    .help("Refresh Telegram metrics")
                    .accessibilityLabel("Refresh Telegram metrics")
                }
            }

            if let historyError {
                ErrorBanner(message: historyError) { self.historyError = nil }
            }

            if let report = displayedReport {
                if metricsFixture == nil, reportQuery != query {
                    lastGoodNotice(query: query)
                }
                metricsOverview(report)
                    .opacity(metricsLoading && reportQuery != query && metricsFixture == nil ? 0.72 : 1)
                HStack(spacing: 8) {
                    Meta(text: "Updated \(TelegramMetricsDate.display(report.generatedAt))")
                    if metricsFixture == nil, reportQuery != query {
                        Meta(text: "· Showing \(queryDescription(reportQuery))")
                    }
                    if metricsLoading && metricsFixture == nil {
                        ProgressView().controlSize(.mini)
                    }
                }
            } else if metricsLoading && metricsFixture == nil {
                VStack(spacing: 10) {
                    ProgressView()
                    Text("Loading Telegram metrics…")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
                .frame(maxWidth: .infinity, minHeight: 180)
                .card(fill: Theme.surface)
            } else if let metricsError {
                emptyState(
                    title: "Metrics are unavailable",
                    detail: metricsError,
                    icon: .graph
                )
            } else {
                emptyState(
                    title: "No Telegram metrics yet",
                    detail: "Metrics will appear after the bot receives accepted messages.",
                    icon: .graph
                )
            }
        }
    }

    @ViewBuilder
    private var connection: some View {
        TelegramConnectionSection(store: store, settings: store.settings)
            .disabled(store.settingsBusy)
    }

    private var displayedReport: ChannelMetricsResponse? { metricsFixture ?? report }

    private func metricsOverview(_ report: ChannelMetricsResponse) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            LazyVGrid(
                columns: Array(repeating: GridItem(.flexible(minimum: 0), spacing: 12, alignment: .topLeading), count: metricColumnCount),
                spacing: 12
            ) {
                TelegramMetricTile(
                    title: "Connection",
                    value: connectionStateTitle(report.connection.state),
                    detail: report.connection.botUsername.map { "@\($0)" } ?? "Telegram bot status",
                    icon: .telegram,
                    tint: connectionTone(report.connection.state)
                )
                TelegramMetricTile(
                    title: "Received",
                    value: MetricsFormat.compact(report.totals.receivedMessages),
                    detail: "accepted messages in range",
                    icon: .arrowNW,
                    tint: Theme.accent
                )
                TelegramMetricTile(
                    title: "Replies",
                    value: MetricsFormat.compact(report.totals.replies),
                    detail: "logical replies sent",
                    icon: .arrowTurn,
                    tint: Theme.teal
                )
                TelegramMetricTile(
                    title: "Response latency · p95",
                    value: MetricsFormat.duration(report.totals.p95ResponseMs),
                    detail: "average \(MetricsFormat.duration(report.totals.avgResponseMs))",
                    icon: .auto,
                    tint: Theme.sky
                )
                TelegramMetricTile(
                    title: "Estimated cost",
                    value: report.totals.estimatedCostUsd.map(MetricsFormat.cost) ?? "Unavailable",
                    detail: costDetail(report.totals),
                    icon: .dollar,
                    tint: report.totals.unpricedCalls + report.totals.subscriptionCalls > 0 ? Theme.attention : Theme.textMuted
                )
                TelegramMetricTile(
                    title: "Needs attention",
                    value: MetricsFormat.compact(report.totals.awaitingApproval + report.totals.awaitingInput),
                    detail: "\(report.totals.awaitingApproval) approvals · \(report.totals.awaitingInput) inputs waiting",
                    icon: .warning,
                    tint: report.totals.awaitingApproval + report.totals.awaitingInput > 0 ? Theme.attention : Theme.success
                )
            }
            .onGeometryChange(for: Int.self) { geometry in
                geometry.size.width >= 684 ? 3 : geometry.size.width >= 452 ? 2 : 1
            } action: { metricColumnCount = $0 }

            TelegramConnectionMetricsCard(
                connection: report.connection,
                conversationFiltered: metricsFixture == nil
                    ? reportQuery?.conversationID != nil : selectedConversationID != nil
            )

            if report.totals.receivedMessages == 0 && report.totals.replies == 0 && report.totals.llmCalls == 0 {
                emptyState(
                    title: "No Telegram activity in this range",
                    detail: "Accepted messages, replies and recorded model usage will appear here.",
                    icon: .chat
                )
            }

            TelegramMetricsBacklogCard(totals: report.totals)
            TelegramMetricsTimelineCharts(report: report)

            LazyVGrid(columns: [GridItem(.adaptive(minimum: 320), spacing: 16, alignment: .topLeading)], spacing: 16) {
                ChannelTimingCard(totals: report.totals)
                ChannelUsageCard(totals: report.totals)
                TelegramMetricsReliabilityCard(totals: report.totals)
                TelegramMetricsParticipationCard(totals: report.totals)
                TelegramMetricsModelsCard(models: report.models)
            }

            TelegramMetricsConversationsCard(
                conversations: report.conversations,
                selectedID: $selectedConversationID,
                openHistory: openTelegramHistory
            )
        }
    }

    private func lastGoodNotice(query: TelegramMetricsQuery) -> some View {
        HStack(spacing: 8) {
            AppIcon(metricsLoading ? .refresh : .history)
            Text(metricsLoading
                 ? "Refreshing \(query.range.rawValue) metrics; the last successful report remains visible."
                 : "The latest request failed; showing \(queryDescription(reportQuery)).")
                .font(.system(size: Theme.micro))
            Spacer(minLength: 0)
        }
        .foregroundStyle(Theme.attention)
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .background(Theme.attentionSurface, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
    }

    private func emptyState(title: String, detail: String, icon: AppIcon.Name) -> some View {
        VStack(spacing: 8) {
            AppIcon(icon, size: 22)
                .foregroundStyle(Theme.textMuted)
            Text(title)
                .font(.system(size: Theme.secondary, weight: .semibold))
            Text(detail)
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textMuted)
                .multilineTextAlignment(.center)
        }
        .frame(maxWidth: .infinity, minHeight: 104)
        .padding(16)
        .card(fill: Theme.surface)
    }

    @MainActor
    private func loadMetrics(for key: TelegramMetricsLoadKey) async {
        let requestID = UUID()
        activeRequestID = requestID
        metricsLoading = true
        metricsError = nil
        defer {
            if activeRequestID == requestID {
                activeRequestID = nil
                metricsLoading = false
            }
        }

        guard let api = store.api else {
            metricsError = "The local server is not connected. Retry after it finishes starting."
            return
        }

        do {
            let next = try await api.channelMetrics(
                range: key.query.range,
                tzOffsetMinutes: key.query.tzOffsetMinutes,
                conversationID: key.query.conversationID
            )
            guard !Task.isCancelled, activeRequestID == requestID else { return }
            report = next
            reportQuery = key.query
        } catch is CancellationError {
            return
        } catch {
            guard !Task.isCancelled, activeRequestID == requestID else { return }
            metricsError = Self.metricsErrorMessage(error)
        }
    }

    private func conversationFilterOptions(report: ChannelMetricsResponse?) -> [String?] {
        let metricIDs = report?.conversations.map(\.id) ?? []
        let knownIDs = store.conversations.filter { $0.source == "telegram" }.map(\.id)
        return [nil] + Set(metricIDs + knownIDs).sorted().map(Optional.some)
    }

    private func conversationTitle(_ id: String?, report: ChannelMetricsResponse?) -> String {
        guard let id else { return "All conversations" }
        if let title = report?.conversations.first(where: { $0.id == id })?.title { return title }
        return store.conversations.first(where: { $0.id == id })?.displayTitle ?? id
    }

    private func openTelegramHistory(_ id: String) {
        Task { @MainActor in
            if !store.conversations.contains(where: { $0.id == id && $0.source == "telegram" }) {
                await store.reloadConversations()
            }
            guard store.selection == .telegramChannel else { return }
            guard store.conversations.contains(where: { $0.id == id && $0.source == "telegram" }) else {
                historyError = "This conversation is not available in history. Refresh the channel and try again."
                return
            }
            store.selectTelegramConversation(id: id)
        }
    }

    private func costDetail(_ totals: ChannelMetricsTotals) -> String {
        let unknown = [
            totals.unpricedCalls > 0 ? "\(totals.unpricedCalls) unpriced" : nil,
            totals.subscriptionCalls > 0 ? "\(totals.subscriptionCalls) subscription billed" : nil,
        ].compactMap { $0 }.joined(separator: " · ")
        if totals.estimatedCostUsd != nil {
            if !unknown.isEmpty { return "Known priced usage · partial · \(unknown)" }
            return totals.llmCalls == 0 ? "No recorded LLM usage" : "Priced recorded LLM usage"
        }
        if !unknown.isEmpty { return "No priced usage · \(unknown)" }
        return "No recorded cost estimate"
    }

    private func queryDescription(_ query: TelegramMetricsQuery?) -> String {
        guard let query else { return "the last successful report" }
        let scope = query.conversationID.map { conversationTitle($0, report: report) } ?? "all conversations"
        return "last successful \(query.range.rawValue) · \(scope)"
    }

    private func connectionStateTitle(_ state: String) -> String {
        switch state.lowercased() {
        case "connected", "running", "ready": "Connected"
        case "disabled", "stopped": "Paused"
        case "error", "failed", "disconnected": "Disconnected"
        case "starting", "connecting", "reconnecting": "Connecting"
        default: state.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    private func connectionTone(_ state: String) -> Color {
        switch state.lowercased() {
        case "connected", "running", "ready": Theme.success
        case "disabled", "stopped": Theme.textMuted
        case "error", "failed", "disconnected": Theme.danger
        case "starting", "connecting", "reconnecting": Theme.attention
        default: Theme.textMuted
        }
    }

    private static func metricsErrorMessage(_ error: Error) -> String {
        if let error = error as? APIError, error.statusCode == 404 {
            return "Telegram metrics are not available on this server version."
        }
        if let error = error as? APIError, error.statusCode == 401 || error.statusCode == 403 {
            return "The local server refused this metrics request."
        }
        return "Telegram metrics could not be loaded. Check the local server connection and retry."
    }
}

private struct TelegramMetricsQuery: Hashable {
    let range: MetricsRange
    let conversationID: String?
    let tzOffsetMinutes: Int
}

private struct TelegramMetricsLoadKey: Hashable {
    let query: TelegramMetricsQuery
    let refreshGeneration: Int
    let booted: Bool
    let section: TelegramChannelSection
}

private struct TelegramMetricTile: View {
    let title: String
    let value: String
    let detail: String
    let icon: AppIcon.Name
    let tint: Color

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                AppIcon(icon, size: Theme.micro)
                    .foregroundStyle(tint)
                SectionTitle(text: title, size: .panel)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
            Text(value)
                .font(.system(size: 22, weight: .semibold, design: .rounded))
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.65)
            Meta(text: detail)
                .lineLimit(3)
                .truncationMode(.tail)
                .help(detail)
        }
        .frame(maxWidth: .infinity, minHeight: 100, maxHeight: 100, alignment: .topLeading)
        .padding(13)
        .card(fill: Theme.surface)
    }
}

private struct TelegramConnectionMetricsCard: View {
    let connection: ChannelConnectionMetrics
    let conversationFiltered: Bool

    private var tone: Color {
        switch connection.state.lowercased() {
        case "connected", "running", "ready": Theme.success
        case "error", "failed", "disconnected": Theme.danger
        case "starting", "connecting", "reconnecting": Theme.attention
        default: Theme.textMuted
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionTitle(text: "Channel status")
            HStack {
                StatusText(text: connection.state.replacingOccurrences(of: "_", with: " ").capitalized, color: tone)
                Spacer()
                if let username = connection.botUsername, !username.isEmpty { Meta(text: "@\(username)") }
            }
            Rectangle().fill(Theme.border).frame(height: 1)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 180), spacing: 20)], alignment: .leading, spacing: 12) {
                connectionTime(label: "Last received", value: connection.lastReceivedAt)
                connectionTime(label: "Last sent", value: connection.lastSentAt)
                VStack(alignment: .leading, spacing: 4) {
                    Meta(text: "Disconnects")
                    Text(connection.disconnects, format: .number)
                        .font(.system(size: Theme.secondary, weight: .medium))
                        .monospacedDigit()
                }
            }
            if conversationFiltered {
                Meta(text: "Last message times are scoped to the selected conversation; connection state is channel-wide.")
            }
            if let lastError = connection.lastError, !lastError.isEmpty {
                Text(lastError)
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.danger)
                    .textSelection(.enabled)
            }
        }
        .padding(16)
        .card(fill: Theme.surface)
    }

    private func connectionTime(label: String, value: String?) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Meta(text: label)
            Text(TelegramMetricsDate.display(value))
                .font(.system(size: Theme.secondary, weight: .medium))
                .lineLimit(1)
        }
    }
}

private struct TelegramMetricsFixtureKey: EnvironmentKey {
    static let defaultValue: ChannelMetricsResponse? = nil
}

private struct TelegramChannelPreviewSectionKey: EnvironmentKey {
    static let defaultValue: TelegramChannelSection? = nil
}

extension EnvironmentValues {
    var telegramMetricsFixture: ChannelMetricsResponse? {
        get { self[TelegramMetricsFixtureKey.self] }
        set { self[TelegramMetricsFixtureKey.self] = newValue }
    }

    var telegramChannelPreviewSection: TelegramChannelSection? {
        get { self[TelegramChannelPreviewSectionKey.self] }
        set { self[TelegramChannelPreviewSectionKey.self] = newValue }
    }
}
