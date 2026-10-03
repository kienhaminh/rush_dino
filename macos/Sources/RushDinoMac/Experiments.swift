import Foundation
import Observation
import RushDinoCore

/// The Experiments screen: Variants built against the live configuration,
/// inputs run as Trials with live progress, and the results the operator
/// judges, applies or promotes.
@MainActor
@Observable
final class Experiments {
    /// What a Variant editor starts from and offers.
    struct Options {
        var profiles: [ProviderProfileSummary] = []
        var models: [String: [String]] = [:]
        var skills: [String] = []
        var tools: [String] = []
        var compaction = CompactionSettings(maxContextTokens: 200_000, threshold: 0.75, keepRecent: 0.4)
        var agentPrompt: String?
        var userPreferences: String?
        var defaultProfileID: String?
    }

    /// How many Variants and inputs an Experiment holds, for the list.
    struct Summary: Equatable {
        var variants: Int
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

    /// The last save of each Variant, for its token delta.
    var saved: [String: VariantSaved] = [:]
    /// The input being run and its Trials, polled until every Trial ends.
    var running: TrialsResponse?
    var experimentCap: CapEntry?
    var refusal: WorkspaceRefusal?
    var verdicts: [String: VerdictState] = [:]
    var applied: [String: ApplyReport] = [:]
    var promotions: [String: Promotion] = [:]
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
                    return (id, Summary(variants: view.activeVariants.count, inputs: await results?.inputs.count ?? 0))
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
            summaries[id] = Summary(variants: loadedView.activeVariants.count, inputs: loadedResults.inputs.count)
            for input in loadedResults.inputs where verdicts[input.id] == nil {
                verdicts[input.id] = VerdictState(verdict: input.verdict)
            }
        }
        await loadCap(api: api)
    }

    /// Profiles, models, skills, tools, compaction defaults and prompt files.
    func loadOptions(api: APIClient) async {
        async let profiles = try? api.getProfiles()
        async let config = try? api.getJSON("/api/config")
        async let skills = try? api.getSkills()
        async let tools = try? api.getRegisteredTools()
        async let soul = try? api.getJSON("/api/system/soul-memory")
        var next = Options()
        next.profiles = await profiles ?? []
        if let config = await config {
            next.compaction = CompactionSettings(config: config)
            next.defaultProfileID = config["default_profile_id"]?.stringValue
        }
        next.skills = (await skills?.items.map(\.name) ?? []).sorted()
        next.tools = VariantDraft.offeredTools(await tools?.tools.map(\.name) ?? [])
        let files = await soul?["identityFiles"]?.arrayValue ?? []
        func content(_ name: String) -> String? {
            files.first { $0["name"]?.stringValue == name }.flatMap {
                $0["exists"]?.boolValue == false ? nil : $0["content"]?.stringValue
            }
        }
        next.agentPrompt = content("AGENTS.md")
        next.userPreferences = content("USER.md")
        for profile in next.profiles {
            next.models[profile.id] = (try? await api.profileModels(id: profile.id)) ?? [profile.defaultModel]
        }
        options = next
    }

    func create(name: String, description: String, api: APIClient) async -> Bool {
        var created: Experiment?
        await attempt("The Experiment could not be created.") {
            created = try await api.createExperiment(name: name, description: description)
        }
        guard let created else { return false }
        list.insert(created, at: 0)
        await select(created.id, api: api)
        return true
    }

    func archive(api: APIClient) async {
        guard let id = selectedID else { return }
        await attempt("The Experiment could not be archived.") {
            try await api.archiveExperiment(id)
            selectedID = nil
        }
        await loadList(api: api)
    }

    /// Saves the draft; the returned save carries the static token delta.
    func save(_ draft: VariantDraft, api: APIClient) async -> VariantSaved? {
        guard let id = selectedID else { return nil }
        var result: VariantSaved?
        await attempt("The Variant could not be saved.") {
            result = try await api.saveVariant(experimentID: id, draft)
        }
        if let result {
            saved[result.variant.id] = result
            await loadSelected(api: api)
        }
        return result
    }

    func archiveVariant(_ variantID: String, api: APIClient) async {
        guard let id = selectedID else { return }
        await attempt("The Variant could not be archived.") {
            try await api.archiveVariant(experimentID: id, variantID: variantID)
        }
        await loadSelected(api: api)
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
                await self.loadCap(api: api)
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

    private func loadCap(api: APIClient) async {
        experimentCap = try? await api.getLimitsToday().caps.first { $0.scope == "experiment" }
    }

    // MARK: Verdicts and outcomes

    func verdict(for input: InputResults) -> VerdictState {
        verdicts[input.id] ?? VerdictState(verdict: input.verdict)
    }

    func updateVerdict(_ inputID: String, _ change: (inout VerdictState) -> Void) {
        guard let input = results?.inputs.first(where: { $0.id == inputID }) else { return }
        var state = verdict(for: input)
        change(&state)
        verdicts[inputID] = state
    }

    func saveVerdict(_ inputID: String, api: APIClient) async -> VerdictSaved? {
        guard let id = selectedID, let state = verdicts[inputID], state.canSave else { return nil }
        busy.insert(inputID)
        defer { busy.remove(inputID) }
        var result: VerdictSaved?
        await attempt("The verdict could not be saved.") {
            result = try await api.saveVerdict(experimentID: id, inputID: inputID, state)
        }
        if let result { verdicts[inputID] = VerdictState(verdict: result.verdict) }
        await loadSelected(api: api)
        return result
    }

    func judge(_ inputID: String, api: APIClient) async {
        guard let id = selectedID else { return }
        busy.insert("judge:\(inputID)")
        defer { busy.remove("judge:\(inputID)") }
        await attempt("The blind comparison failed.") {
            _ = try await api.judgeInput(experimentID: id, inputID: inputID)
        }
        await loadSelected(api: api)
    }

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

    /// "Make default": starts promoting the Variant through the risk tiers.
    func promote(variantID: String, api: APIClient) async {
        guard let id = selectedID else { return }
        busy.insert("promote:\(variantID)")
        defer { busy.remove("promote:\(variantID)") }
        await attempt("The Variant could not be made the default.") {
            promotions[variantID] = try await api.promoteVariant(experimentID: id, variantID: variantID)
        }
    }

    func decide(_ promotion: Promotion, _ action: String, api: APIClient) async {
        await attempt("The promotion could not be updated.") {
            promotions[promotion.variantId] = try await api.decidePromotion(promotion.id, action)
        }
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
        case "variant_not_winner": "Record a verdict naming this Variant's Trial as winner first."
        case "promotion_no_changes": "This Variant already matches the live configuration."
        case "variant_tool_blocked": "The Variant names a tool blocked in Trials."
        case "variant_unknown_reference": "The Variant names a skill, tool, agent or model that no longer exists."
        case "experiment_archived": "The Experiment is archived."
        default: "\(fallback) (\(code))"
        }
    }
}
