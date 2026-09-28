import RushDinoCore

/// Editable copy of an agent. Every field is sent on save, so clearing a
/// value clears it on disk.
struct AgentDraft {
    var name = ""
    var description = ""
    var icon = "🦖"
    var instructions = ""
    var tools: Set<String> = ["agent_inbox"]
    var skills: Set<String> = []
    var inboxEnabled = true
    var claimTags = ""
    private(set) var toolCatalog: [RegisteredToolItem] = []
    private(set) var skillCatalog: [AvailableSkill] = []
    private var seededInstructions = ""

    init() {}

    @MainActor init(agent: AgentSummary?, store: AppStore) {
        let runtime = store.agentRuntime
        if let agent {
            description = agent.description
            icon = agent.emoji
            tools = Set(commaList(agent.tools))
            skills = Set(runtime?.skills.map(\.name) ?? [])
            instructions = agentInstructions(runtime, agentID: agent.id)
            seededInstructions = instructions
            inboxEnabled = agent.inboxEnabled
            claimTags = agent.claimTags ?? ""
        }
        toolCatalog = agentToolCatalog(store.registeredTools, including: Array(tools))
        var skillMap = Dictionary(store.availableSkills.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
        for name in skills where skillMap[name] == nil {
            let known = runtime?.skills.first { $0.name == name }
            skillMap[name] = AvailableSkill(name: name, description: known?.description ?? "")
        }
        skillCatalog = skillMap.values.sorted { $0.name < $1.name }
    }

    /// Why the new agent's id can't be used, or nil when it is free.
    @MainActor func idProblem(store: AppStore) -> String? {
        let id = store.agentID(from: name)
        if id.isEmpty { return name.isEmpty ? nil : "Use letters or numbers." }
        if id == "main" { return "main is reserved for the main conversation." }
        if store.agents.contains(where: { $0.id == id }) { return "\(id) is already used by another agent." }
        return nil
    }

    @MainActor func canSave(isNew: Bool, store: AppStore) -> Bool {
        (!isNew || (!store.agentID(from: name).isEmpty && idProblem(store: store) == nil))
            && !description.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !tools.isEmpty
    }

    func request(for agent: AgentSummary?) -> PersistAgentRequest {
        PersistAgentRequest(
            name: agent?.id ?? name.trimmingCharacters(in: .whitespaces),
            description: description.trimmingCharacters(in: .whitespacesAndNewlines),
            // Empty keeps the prompt on disk, so an untouched field never rewrites it.
            systemPrompt: instructions == seededInstructions ? "" : instructions,
            icon: icon.trimmingCharacters(in: .whitespaces).isEmpty ? nil : icon,
            tools: tools.sorted().joined(separator: ", "),
            skills: skills.sorted().joined(separator: ", "),
            inboxEnabled: inboxEnabled,
            dataCapable: agent?.dataCapable ?? false,
            claimTags: commaList(claimTags).joined(separator: ", "),
            create: agent == nil
        )
    }
}
