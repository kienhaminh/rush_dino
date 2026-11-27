/// Pages of the Settings screen, listed in its side list in this order.
enum SettingsSection: String, CaseIterable, Identifiable {
    case general, providers, apiKeys, security, metrics

    var id: String { rawValue }

    var title: String {
        switch self {
        case .general: "General"
        case .metrics: "Metrics"
        case .providers: "Providers"
        case .apiKeys: "API Keys"
        case .security: "Security"
        }
    }

    /// SF Symbol shown in the settings sidebar.
    var symbol: String {
        switch self {
        case .general: "slider.horizontal.3"
        case .metrics: "chart.bar"
        case .providers: "cpu"
        case .apiKeys: "key"
        case .security: "shield"
        }
    }

    var summary: String {
        switch self {
        case .general: "Appearance, behavior and your local server connection."
        case .metrics: "Usage, cost and latency across your workspace."
        case .providers: "Manage the AI providers available to your workspace."
        case .apiKeys: "Credentials for search and connected tools."
        case .security: "Authentication and network access for your local server."
        }
    }
}
