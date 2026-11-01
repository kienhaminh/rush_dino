import Foundation
import Observation
import RushDinoCore

/// The Experiments screen: the models an Experiment compares, inputs run as
/// Trials of the current harness with live progress, and the results side by
/// side, where the operator may apply one Trial's file changes.
@MainActor
@Observable
final class Experiments {
    /// The models a picker offers, by provider profile.
    struct Options {
        var profiles: [ProviderProfileSummary] = []
        var models: [String: [String]] = [:]

        /// Every offered model, profile by profile.
        var all: [ExperimentModel] {
            profiles.flatMap { profile in
                (models[profile.id] ?? []).map { ExperimentModel(profileId: profile.id, model: $0) }
            }
        }

        func profileName(_ id: String) -> String {
            profiles.first { $0.id == id }?.name ?? id
        }
    }

    /// How many models and inputs an Experiment holds, for the list.
    struct Summary: Equatable {
        var models: Int
        var inputs: Int
    }

    var list: [Experiment] = []
    var summaries: [String: Summary] = [:]
    var selectedID: String?
    var view: ExperimentView?
    var results: ExperimentResults?
    var options = Options()
    var loading = false
    var error: String?

    /// The input being run and its Trials, polled until every Trial ends.
    var running: TrialsResponse?
    var refusal: WorkspaceRefusal?
    var applied: [String: ApplyReport] = [:]
    var busy: Set<String> = []

    @ObservationIgnored private var pollTask: Task<Void, Never>?

    var activeExperiments: [Experiment] { list.filter { $0.archivedAt == nil } }

    func loadList(api: APIClient) async {
        await attempt("Experiments could not be loaded.") {
            list = try await api.getExperiments()
            if selectedID == nil { selectedID = activeExperiments.first?.id }
        }
        await loadSelected(api: api)
        await loadSummaries(api: api)
    }

    /// Counts for every Experiment in the list, fetched once per list load.
    private func loadSummaries(api: APIClient) async {
        let ids = activeExperiments.map(\.id).filter { summaries[$0] == nil }
        let loaded = await withTaskGroup(of: (String, Summary)?.self) { group in
            for id in ids {
                group.addTask {
                    async let view = try? api.getExperiment(id)
                    async let results = try? api.getExperimentResults(id)
                    guard let view = await view else { return nil }
                    return (id, Summary(models: view.models.count, inputs: await results?.inputs.count ?? 0))
                }
            }
            var all: [String: Summary] = [:]
            for await item in group {
                if let item { all[item.0] = item.1 }
            }
            return all
        }
        summaries.merge(loaded) { _, new in new }
    }

    func select(_ id: String?, api: APIClient) async {
        guard id != selectedID else { return }
        selectedID = id
        view = nil
        results = nil
        running = nil
        refusal = nil
        await loadSelected(api: api)
    }

    func loadSelected(api: APIClient) async {
        guard let id = selectedID else { return }
        loading = true
        defer { loading = false }
        await attempt("The Experiment could not be loaded.") {
            async let view = api.getExperiment(id)
            async let results = api.getExperimentResults(id)
            let (loadedView, loadedResults) = try await (view, results)
            guard id == selectedID else { return }
            self.view = loadedView
            self.results = loadedResults
            summaries[id] = Summary(models: loadedView.models.count, inputs: loadedResults.inputs.count)
        }
    }

    /// Profiles and the models each offers.
    func loadOptions(api: APIClient) async {
        var next = Options()
        next.profiles = (try? await api.getProfiles()) ?? []
        for profile in next.profiles {
            next.models[profile.id] = (try? await api.profileModels(id: profile.id)) ?? [profile.defaultModel]
        }
        options = next
    }

    func create(_ draft: ExperimentDraft, api: APIClient) async -> Bool {
        var created: ExperimentView?
        await attempt("The Experiment could not be created.") {
            created = try await api.createExperiment(draft)
        }
        guard let created else { return false }
        list.insert(created.experiment, at: 0)
        await select(created.id, api: api)
        return true
    }

    /// Replaces the models later inputs run; finished Trials keep theirs.
    func setModels(_ models: [ExperimentModel], api: APIClient) async {
        guard let id = selectedID else { return }
        await attempt("The models could not be changed.") {
            let updated = try await api.setExperimentModels(id, models: models)
            guard id == selectedID else { return }
            view = updated
            summaries[id]?.models = updated.models.count
        }
    }

    func archive(api: APIClient) async {
        guard let id = selectedID else { return }
        await attempt("The Experiment could not be archived.") {
            try await api.archiveExperiment(id)
            selectedID = nil
        }
        await loadList(api: api)
    }

    // MARK: Running

    var isRunning: Bool { running.map { !$0.finished } ?? false }

    func run(input: String, projectID: String?, repeats: Int?, api: APIClient) async {
        guard let id = selectedID else { return }
        refusal = nil
        do {
            running = try await api.runTrials(experimentID: id, input: input, projectID: projectID, repeats: repeats)
            error = nil
            poll(api: api)
        } catch let failure as APIError where failure.code == WorkspaceRefusal.code {
            refusal = WorkspaceRefusal(message: failure.message)
            error = refusal == nil ? failure.message : nil
        } catch {
            self.error = Self.describe(error, fallback: "The input could not be run.")
        }
    }

    func stop(api: APIClient) async {
        guard let id = selectedID else { return }
        await attempt("The Trials could not be stopped.") {
            try await api.stopTrials(experimentID: id)
        }
        await refreshRunning(api: api)
        await loadSelected(api: api)
    }

    /// Polls the running input until every Trial has ended.
    func poll(api: APIClient) {
        pollTask?.cancel()
        pollTask = Task { [weak self] in
            while let self, !Task.isCancelled, self.isRunning {
                await self.refreshRunning(api: api)
                try? await Task.sleep(for: .milliseconds(700))
            }
            await self?.loadSelected(api: api)
        }
    }

    /// Waits until the running input has finished; the smoke test uses it.
    func waitForRun(timeout: Duration) async -> Bool {
        let deadline = ContinuousClock.now + timeout
        while isRunning, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(200))
        }
        await pollTask?.value
        return !isRunning
    }

    private func refreshRunning(api: APIClient) async {
        guard let current = running else { return }
        if let next = try? await api.getInputTrials(experimentID: current.input.experimentId, inputID: current.input.id) {
            running = next
        }
    }

    // MARK: Outcomes

    /// "Apply this side": writes the Trial's diff to its Project folder.
    func apply(trialID: String, api: APIClient) async -> ApplyReport? {
        guard let id = selectedID else { return nil }
        busy.insert("apply:\(trialID)")
        defer { busy.remove("apply:\(trialID)") }
        var report: ApplyReport?
        await attempt("The Trial's changes could not be applied.") {
            report = try await api.applyTrial(experimentID: id, trialID: trialID)
        }
        if let report { applied[trialID] = report }
        return report
    }

    // MARK: Errors

    private func attempt(_ fallback: String, _ work: () async throws -> Void) async {
        do {
            try await work()
            error = nil
        } catch {
            self.error = Self.describe(error, fallback: fallback)
        }
    }

    private static func describe(_ error: Error, fallback: String) -> String {
        guard let failure = error as? APIError, let code = failure.code else { return fallback }
        return switch code {
        case "experiment_unknown_reference": "A model or profile no longer exists."
        case "experiment_archived": "The Experiment is archived."
        default: "\(fallback) (\(code))"
        }
    }
}
