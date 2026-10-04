import Foundation
import RushDinoCore

/// Metrics screen state. A request ID drops responses for a stale range.
extension AppStore {
    func loadMetricsReport() async {
        guard let api else { return }
        let requestID = UUID()
        metricsRequestID = requestID
        let range = metricsRange
        metricsLoading = true
        defer {
            if requestID == metricsRequestID { metricsLoading = false }
        }
        do {
            let offset = TimeZone.current.secondsFromGMT() / 60
            let report = try await api.getMetrics(range: range, tzOffsetMinutes: offset)
            guard !Task.isCancelled, requestID == metricsRequestID else { return }
            metricsReport = report
            metricsError = nil
        } catch {
            guard !Task.isCancelled, requestID == metricsRequestID else { return }
            metricsError = "Metrics could not be loaded. Check the connection and retry."
        }
        await loadTokenAnalytics()
    }

    func selectMetricsRange(_ range: MetricsRange) {
        guard range != metricsRange else { return }
        metricsRange = range
        Task { await loadMetricsReport() }
    }

    func loadTokenAnalytics() async {
        guard let api else { return }
        await tokenAnalytics.load(api: api, since: metricsRange.since())
    }

    func selectMetricsSection(_ section: TokenAnalytics.Section) {
        guard section != tokenAnalytics.section else { return }
        tokenAnalytics.section = section
        Task { await loadTokenAnalytics() }
    }

    /// Opens a trace from a Metrics item in the trace panel.
    func openMetricsTrace(_ traceID: String) {
        traceTarget = TraceTarget(traceID: traceID, scope: TraceQuery())
    }
}
