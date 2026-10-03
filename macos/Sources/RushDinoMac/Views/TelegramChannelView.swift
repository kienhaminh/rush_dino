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

        VStack(spacing: 0) {
            controlBar
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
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
                .padding(.horizontal, 24)
                .padding(.top, 12)
                .padding(.bottom, 40)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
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

    /// Tabs on the left; the range, the conversation filter and refresh on the right of the Overview.
    private var controlBar: some View {
        HStack(spacing: 10) {
            OpsTabs(label: "Telegram section", selection: $section, options: TelegramChannelSection.allCases, title: \.rawValue)
            Spacer(minLength: 8)
            if section == .overview {
                SegmentedControl("Metrics range", selection: $range, title: \.label)
                    .controlSize(.small)
                    .fixedSize()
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
                        ProgressView().controlSize(.small)
                    } else {
                        Image(systemName: "arrow.clockwise")
                    }
                }
                .buttonStyle(.icon)
                .disabled(metricsLoading && metricsFixture == nil)
                .hoverHint("Refresh Telegram metrics")
            }
        }
        .padding(.horizontal, 24)
        .padding(.top, 2)
        .padding(.bottom, 6)
    }

    private func overview(query: TelegramMetricsQuery) -> some View {
        VStack(alignment: .leading, spacing: 12) {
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
                    Text("Updated \(TelegramMetricsDate.display(report.generatedAt))")
                    if metricsFixture == nil, reportQuery != query {
                        Text("· Showing \(queryDescription(reportQuery))")
                    }
                    if metricsLoading && metricsFixture == nil {
                        ProgressView().controlSize(.mini)
                    }
                }
                .font(.system(size: 12))
                .foregroundStyle(Theme.textSubtle)
                .padding(.top, 12)
            } else if metricsLoading && metricsFixture == nil {
                VStack(spacing: 10) {
                    ProgressView()
                    Text("Loading Telegram metrics…")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
                .frame(maxWidth: .infinity, minHeight: 180)
            } else if let metricsError {
                emptyState(
                    title: "Metrics are unavailable",
                    detail: metricsError,
                    symbol: "chart.xyaxis.line"
                )
            } else {
                emptyState(
                    title: "No Telegram metrics yet",
                    detail: "Metrics will appear after the bot receives accepted messages.",
                    symbol: "chart.xyaxis.line"
                )
            }
        }
    }

    @ViewBuilder
    private var connection: some View {
        TelegramConnectionSection(store: store, settings: store.settings)
            .disabled(store.settingsBusy)
            .frame(maxWidth: 680)
            .frame(maxWidth: .infinity)
    }

    private var displayedReport: ChannelMetricsResponse? { metricsFixture ?? report }

    private func metricsOverview(_ report: ChannelMetricsResponse) -> some View {
        let totals = report.totals
        let waiting = totals.awaitingApproval + totals.awaitingInput
        let costs = report.timeline.compactMap(\.estimatedCostUsd)
        return VStack(alignment: .leading, spacing: 0) {
            Columns(spacing: 36) {
                HeadlineStat(
                    label: "Received", value: MetricsFormat.compact(totals.receivedMessages), caption: "accepted messages",
                    spark: report.timeline.map { Double($0.receivedMessages) }, sparkColor: Theme.Series.teal
                )
                HeadlineStat(
                    label: "Replies", value: MetricsFormat.compact(totals.replies),
                    caption: "\(MetricsFormat.percent(totals.replies, of: totals.receivedMessages)) of received",
                    spark: report.timeline.map { Double($0.replies) }, sparkColor: Theme.Series.indigo
                )
                HeadlineStat(
                    label: "Response · p95", value: MetricsFormat.duration(totals.p95ResponseMs),
                    caption: "average \(MetricsFormat.duration(totals.avgResponseMs))"
                )
                HeadlineStat(
                    label: "Est. cost", value: totals.estimatedCostUsd.map(MetricsFormat.cost) ?? "Unavailable",
                    caption: costCaption(totals), spark: costs, sparkColor: Theme.Series.amber
                )
            }
            .padding(.bottom, 4)

            Columns(spacing: 36) {
                MinorStat(
                    label: "Connection", value: connectionStateTitle(report.connection.state),
                    note: report.connection.botUsername.map { "@\($0)" }, dot: connectionDot(report.connection.state), stacked: true
                )
                MinorStat(
                    label: "Needs attention", value: waiting.formatted(),
                    note: waiting > 0 ? "\(totals.awaitingApproval) approval\(totals.awaitingApproval == 1 ? "" : "s") · \(totals.awaitingInput) input\(totals.awaitingInput == 1 ? "" : "s")" : "nothing waiting",
                    tone: waiting > 0 ? .attention : nil
                )
                MinorStat(label: "Conversations", value: totals.activeConversations.formatted(), note: "active")
                MinorStat(label: "Participants", value: totals.activeParticipants.formatted(), note: "people who wrote")
                MinorStat(
                    label: "Failed runs", value: totals.failedRuns.formatted(), note: "in range",
                    tone: totals.failedRuns > 0 ? .danger : nil
                )
            }
            .padding(.top, 20)
            .padding(.bottom, 28)

            if totals.receivedMessages == 0 && totals.replies == 0 && totals.llmCalls == 0 {
                emptyState(
                    title: "No Telegram activity in this range",
                    detail: "Accepted messages, replies and recorded model usage will appear here.",
                    symbol: "bubble.left.and.bubble.right"
                )
            }

            WeightedColumns(weights: [1.55, 1], spacing: 28) {
                TelegramMessagesChart(report: report)
                ChannelTimingSection(totals: totals)
            }

            Columns(spacing: 40) {
                ReplyOutcomesSection(totals: totals)
                ChannelUsageSection(totals: totals, models: report.models)
                ChannelStatusSection(
                    connection: report.connection, totals: totals,
                    conversationFiltered: metricsFixture == nil ? reportQuery?.conversationID != nil : selectedConversationID != nil
                )
            }
            .padding(.top, 30)

            TelegramConversationsTable(
                conversations: report.conversations,
                selectedID: $selectedConversationID,
                openHistory: openTelegramHistory
            )
            .padding(.top, 30)
        }
    }

    private func lastGoodNotice(query: TelegramMetricsQuery) -> some View {
        HStack(spacing: 8) {
            Image(systemName: metricsLoading ? "arrow.clockwise" : "clock.arrow.circlepath")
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

    private func emptyState(title: String, detail: String, symbol: String) -> some View {
        VStack(spacing: 8) {
            Image(systemName: symbol)
                .font(.system(size: 22))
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

    private func costCaption(_ totals: ChannelMetricsTotals) -> String {
        let unknown = totals.unpricedCalls + totals.subscriptionCalls
        if totals.estimatedCostUsd != nil {
            if unknown > 0 { return "partial · \(unknown) unpriced \(unknown == 1 ? "call" : "calls")" }
            return totals.llmCalls == 0 ? "no recorded LLM usage" : "priced model usage"
        }
        if unknown > 0 { return "no priced usage · \(unknown) \(unknown == 1 ? "call" : "calls")" }
        return "no recorded cost estimate"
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

    private func connectionDot(_ state: String) -> Color {
        switch state.lowercased() {
        case "connected", "running", "ready": Tone.success.mark
        case "error", "failed", "disconnected": Theme.danger
        case "starting", "connecting", "reconnecting": Tone.attention.mark
        default: Theme.textSubtle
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
