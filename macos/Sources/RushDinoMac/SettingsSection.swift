/// Pages of the Settings screen, listed in its own sidebar under three groups.
enum SettingsSection: String, CaseIterable, Identifiable {
    case general, metrics, providers, codingAgents, apiKeys, security

    var id: String { rawValue }

    enum Group: String, CaseIterable {
        case workspace = "Workspace"
        case ai = "AI"
        case access = "Access"

        var sections: [SettingsSection] { SettingsSection.allCases.filter { $0.group == self } }
    }

    var group: Group {
        switch self {
        case .general, .metrics: .workspace
        case .providers, .codingAgents: .ai
        case .apiKeys, .security: .access
        }
    }

    var title: String {
        switch self {
        case .general: "General"
        case .metrics: "Metrics"
        case .providers: "Providers"
        case .codingAgents: "Coding Agents"
        case .apiKeys: "API Keys"
        case .security: "Security"
        }
    }

    /// SF Symbol shown in the settings sidebar.
    var symbol: String {
        switch self {
        case .general: "gearshape"
        case .metrics: "chart.bar.xaxis"
        case .providers: "cpu"
        case .codingAgents: "terminal"
        case .apiKeys: "key"
        case .security: "lock.shield"
        }
    }

    var summary: String {
        switch self {
        case .general: "Appearance, behavior and your local server connection."
        case .metrics: "Usage, cost and latency across your workspace."
        case .providers: "Manage the AI providers available to your workspace."
        case .codingAgents: "Availability and sign-in status of supported coding agents."
        case .apiKeys: "Credentials for search and connected tools."
        case .security: "Authentication and network access for your local server."
        }
    }
}
