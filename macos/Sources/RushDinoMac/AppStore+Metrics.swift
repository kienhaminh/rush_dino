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
        do {
            let offset = TimeZone.current.secondsFromGMT() / 60
            let report = try await api.getMetrics(range: range, tzOffsetMinutes: offset)
            guard !Task.isCancelled, requestID == metricsRequestID else { return }
            metricsReport = report
            metricsLoading = false
            metricsError = nil
        } catch {
            guard !Task.isCancelled, requestID == metricsRequestID else { return }
            metricsLoading = false
            metricsError = "Metrics could not be loaded. Check the connection and retry."
        }
    }

    func selectMetricsRange(_ range: MetricsRange) {
        guard range != metricsRange else { return }
        metricsRange = range
        Task { await loadMetricsReport() }
    }
}
