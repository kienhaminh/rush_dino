import Foundation
import Observation
import RushDinoCore

/// Token analytics on the Metrics screen: prompt breakdown, cohort comparison,
/// bottleneck rankings and Epoch diffs. A request ID drops stale responses.
@MainActor
@Observable
final class TokenAnalytics {
    enum Section: String, CaseIterable, Identifiable {
        case overview = "Overview"
        case breakdown = "Breakdown"
        case compare = "Compare"
        case bottlenecks = "Bottlenecks"
        case epochs = "Changes"

        var id: String { rawValue }
    }

    static let breakdownDimensions: [CohortDimension] = [.day, .agent, .model]
    static let cohortDimensions: [CohortDimension] = [.model, .agent, .epoch, .purpose]

    var section: Section = .overview
    var loading = false
    var error: String?

    var breakdownDimension: CohortDimension = .day
    var breakdownGroups: [CohortGroup] = []

    /// Values seen per dimension in the range, for the cohort pickers.
    var options: [CohortDimension: [String]] = [:]
    var cohortA = CohortFilter()
    var cohortB = CohortFilter()
    var comparison: CompareResponse?

    var bottlenecks: BottlenecksResponse?

    var epochConversationID = AppStore.defaultDesktopConversationID
    var epochs: [EpochListItem] = []
    var epochA: String?
    var epochB: String?
    var epochDiff: EpochDiffResponse?
    var latestEpochDiff: EpochDiffResponse?

    @ObservationIgnored private var requestID = UUID()

    /// Loads the selected section for the range starting at `since`.
    func load(api: APIClient, since: Date) async {
        let id = UUID()
        requestID = id
        loading = true
        do {
            let range = CohortFilter(from: since)
            switch section {
            case .overview:
                break
            case .breakdown:
                let groups = try await api.cohortGroups(by: breakdownDimension, filter: range)
                guard id == requestID else { return }
                breakdownGroups = groups
            case .compare:
                try await loadOptions(api: api, range: range, id: id)
                if cohortA == CohortFilter(), cohortB == CohortFilter() {
                    comparison = nil
                } else {
                    let response = try await api.compareCohorts(shared: range, a: cohortA, b: cohortB)
                    guard id == requestID else { return }
                    comparison = response
                }
            case .bottlenecks:
                let response = try await api.getBottlenecks(range)
                guard id == requestID else { return }
                bottlenecks = response
            case .epochs:
                let list = try await api.getEpochs(conversationID: epochConversationID).items
                guard id == requestID else { return }
                epochs = list
                latestEpochDiff = nil
                if !list.isEmpty {
                    let latest = try await api.getPendingEpochDiff(conversationID: epochConversationID)
                    guard id == requestID else { return }
                    latestEpochDiff = latest.empty ? nil : latest
                }
                if epochA == nil || !list.contains(where: { $0.epochId == epochA }) {
                    epochA = list.dropLast().last?.epochId ?? list.first?.epochId
                }
                if epochB == nil || !list.contains(where: { $0.epochId == epochB }) {
                    epochB = list.last?.epochId
                }
                if let a = epochA, let b = epochB {
                    let diff = try await api.getEpochDiff(a, b)
                    guard id == requestID else { return }
                    epochDiff = diff
                } else {
                    epochDiff = nil
                }
            }
            loading = false
            error = nil
        } catch {
            guard id == requestID else { return }
            loading = false
            self.error = "Token analytics could not be loaded. Check the connection and retry."
        }
    }

    private func loadOptions(api: APIClient, range: CohortFilter, id: UUID) async throws {
        var found: [CohortDimension: [String]] = [:]
        for dimension in Self.cohortDimensions {
            found[dimension] = try await api.cohortGroups(by: dimension, filter: range).compactMap(\.key)
        }
        guard id == requestID else { return }
        options = found
        if cohortA == CohortFilter(), cohortB == CohortFilter(), let models = found[.model], models.count >= 2 {
            cohortA.model = models[0]
            cohortB.model = models[1]
        }
    }
}

extension CohortFilter {
    /// The filter's value on one cohort picker dimension.
    subscript(dimension: CohortDimension) -> String? {
        get {
            switch dimension {
            case .model: model
            case .agent: agentId
            case .epoch: epochId
            case .purpose: purposes.first
            case .provider: provider
            case .project: projectId
            case .conversation: conversationId
            case .day: nil
            }
        }
        set {
            switch dimension {
            case .model: model = newValue
            case .agent: agentId = newValue
            case .epoch: epochId = newValue
            case .purpose: purposes = newValue.map { [$0] } ?? []
            case .provider: provider = newValue
            case .project: projectId = newValue
            case .conversation: conversationId = newValue
            case .day: break
            }
        }
    }
}
