import RushDinoCore

/// Brain's tabs (docs/features/memory.md): all read-only.
enum BrainTab: String, CaseIterable, Identifiable {
    case memory, pins, dreams, skills

    var id: String { rawValue }

    var title: String {
        switch self {
        case .memory: "Memory"
        case .pins: "Rules & Pins"
        case .dreams: "Dreams"
        case .skills: "Skills"
        }
    }
}

/// The side list a screen shows beside its page.
enum SideList {
    case home, settings
}

/// The rail's sections, in rail order. Each groups the selections it highlights for.
enum RailSection: CaseIterable {
    case home, brain, machine, settings
}

extension AppStore {
    var railSection: RailSection {
        switch selection {
        case .settings: .settings
        case .workspace(.brain), .workspace(.learning), .workspace(.skills): .brain
        case .workspace(.machine): .machine
        default: .home
        }
    }

    /// Home keeps its bots list beside chat and the team; Settings lists its pages; other screens are full width.
    var sideList: SideList? {
        switch railSection {
        case .home: .home
        case .settings: .settings
        case .brain, .machine: nil
        }
    }

    var brainTab: BrainTab {
        switch selection {
        case .workspace(.skills): .skills
        case .workspace(.learning): learningTab == .pins ? .pins : .dreams
        default: .memory
        }
    }

    func openBrain(_ tab: BrainTab) {
        switch tab {
        case .memory: loadDestination(.brain)
        case .pins, .dreams:
            learningTab = tab
            loadDestination(.learning)
        case .skills: loadDestination(.skills)
        }
    }

    /// The team overview, not a member's page.
    func openTeam() {
        agentMemberOpen = false
        loadDestination(.agents)
    }
}
