import RushDinoCore
import SwiftUI

/// Every skill the agents can use: the ones RushDino ships and the ones you wrote. List and Grid
/// open the same detail pane beside the skills.
struct SkillsView: View {
    @Bindable var store: AppStore
    @AppStorage("skillsViewMode") private var viewMode: HerdViewMode = .list
    @State private var filter = SkillFilter.all
    @State private var picked: String?
    @Environment(\.skillsPreviewSelection) private var previewSelection

    private static let paneWidth: CGFloat = 420

    var body: some View {
        PageScaffold(store: store, symbol: Destination.skills.symbol, title: Destination.skills.title) {
            VStack(spacing: 0) {
                if let error = store.skillsError {
                    ErrorBanner(message: error) { store.skillsError = nil }
                }
                if !store.skillsLoaded {
                    DinoLoader(label: "Loading skills…")
                } else if store.skills.isEmpty {
                    empty
                } else {
                    content
                }
            }
        }
        .task { await store.loadSkills() }
    }

    private var selection: String? {
        get { previewSelection ?? picked }
        nonmutating set { picked = newValue }
    }

    private var rows: [SkillRecord] { store.skills.filter(filter.includes) }

    private var groups: [(title: String, rows: [SkillRecord])] {
        [("Yours", rows.filter { !$0.isBuiltIn }), ("Built-in", rows.filter(\.isBuiltIn))].filter { !$0.rows.isEmpty }
    }

    private var shown: SkillRecord? {
        let picked = rows.first { $0.name == selection }
        return viewMode == .list ? picked ?? groups.first?.rows.first : picked
    }

    private var content: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 0) {
                bar
                if rows.isEmpty {
                    Text("No skills match")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textSubtle)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 0) {
                            ForEach(groups, id: \.title) { group($0.title, $0.rows) }
                        }
                        .padding(.bottom, 4)
                    }
                    .scrollIndicators(.never)
                }
            }
            .padding(.horizontal, 24)
            .padding(.top, 4)
            .padding(.bottom, 20)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            if let skill = shown {
                SkillDetailPane(store: store, skill: skill, showsClose: viewMode == .grid, select: { selection = $0 }) { selection = nil }
                    .id(skill.name)
                    .frame(width: Self.paneWidth)
                    .frame(maxHeight: .infinity)
                    .overlay(alignment: .leading) { Rectangle().fill(Theme.border).frame(width: 1) }
                    .transition(.move(edge: .trailing))
            }
        }
        .animation(.easeInOut(duration: 0.18), value: shown?.name)
    }

    private var bar: some View {
        HStack(spacing: 10) {
            SegmentedControl(
                label: "Show skills", selection: $filter, options: SkillFilter.allCases,
                title: { "\($0.title) \(store.skills.filter($0.includes).count)" }
            )
            .controlSize(.small)
            Spacer(minLength: 12)
            HerdViewModePicker(selection: $viewMode, label: "Skills view mode")
            Button { store.askDino("Create a new skill. Ask me what it should do and when it applies.") } label: {
                Label("New skill", systemImage: "plus")
            }
            .buttonStyle(.primary)
        }
        .padding(.top, 2)
        .padding(.bottom, 16)
    }

    private func group(_ title: String, _ skills: [SkillRecord]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text(title).fontWeight(.semibold).foregroundStyle(Theme.textMuted)
                Text("\(skills.count)").foregroundStyle(Theme.textSubtle)
            }
            .font(.system(size: 12))
            .accessibilityAddTraits(.isHeader)
            if viewMode == .grid {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: shown == nil ? 250 : 205), spacing: 12)], spacing: 12) {
                    ForEach(skills) { skill in
                        SkillCard(skill: skill, selected: shown?.name == skill.name) { selection = skill.name }
                    }
                }
            } else {
                LazyVStack(spacing: 6) {
                    ForEach(skills) { skill in
                        SkillRow(skill: skill, selected: shown?.name == skill.name) { selection = skill.name }
                    }
                }
            }
        }
        .padding(.top, 2)
        .padding(.bottom, 20)
    }

    private var empty: some View {
        LabEmptyState(
            symbol: Destination.skills.symbol, title: "No skills yet",
            message: "Ask \(Mascot.name) to create one: describe what it should do and when it applies."
        ) {
            Button { store.askDino("Create a new skill. Ask me what it should do and when it applies.") } label: {
                Label("New skill", systemImage: "plus")
            }
            .buttonStyle(.primary)
        }
    }
}

enum SkillFilter: String, CaseIterable, Hashable {
    case all, builtIn, yours

    var title: String {
        switch self {
        case .all: "All"
        case .builtIn: "Built-in"
        case .yours: "Yours"
        }
    }

    func includes(_ skill: SkillRecord) -> Bool {
        switch self {
        case .all: true
        case .builtIn: skill.isBuiltIn
        case .yours: !skill.isBuiltIn
        }
    }
}

private func toolsLabel(_ skill: SkillRecord, empty: String = "Own tools") -> String {
    switch skill.tools.count {
    case 0: empty
    case 1: "1 tool"
    default: "\(skill.tools.count) tools"
    }
}

private struct SkillRow: View {
    let skill: SkillRecord
    let selected: Bool
    let open: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: open) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(skill.name)
                        .font(.system(size: 13.5, weight: .semibold, design: .monospaced))
                        .lineLimit(1)
                    Text(skill.description)
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.textMuted)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                Spacer(minLength: 8)
                if skill.evals?.lastRun?.status == "failed" {
                    Circle().fill(Theme.danger).frame(width: 6, height: 6).accessibilityLabel("Last eval run failed")
                }
                HerdTag(text: toolsLabel(skill))
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .skillSurface(selected: selected, hovering: hovering)
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityLabel(skill.name)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct SkillCard: View {
    let skill: SkillRecord
    let selected: Bool
    let open: () -> Void
    @State private var hovering = false

    @ViewBuilder private var evalsLine: some View {
        if let evals = skill.evals {
            let failed = skill.evals?.lastRun?.status == "failed"
            Text("\(evals.inputs) evals · \(evals.lastRun.map { $0.status == "failed" ? "last run failed" : $0.status } ?? "never run")")
                .font(.system(size: 11.5))
                .foregroundStyle(failed ? Theme.danger : Theme.textSubtle)
        } else {
            Text("No evals").font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
        }
    }

    var body: some View {
        Button(action: open) {
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(skill.name)
                        .font(.system(size: 14, weight: .semibold, design: .monospaced))
                        .lineLimit(1)
                    evalsLine
                }
                Text(skill.description)
                    .font(.system(size: Theme.secondary))
                    .lineSpacing(3)
                    .foregroundStyle(Theme.textMuted)
                    .lineLimit(3, reservesSpace: true)
                    .multilineTextAlignment(.leading)
                HerdTag(text: toolsLabel(skill, empty: "Agent’s own tools"))
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .skillSurface(selected: selected, hovering: hovering)
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityLabel(skill.name)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private extension View {
    func skillSurface(selected: Bool, hovering: Bool) -> some View {
        background(selected ? Theme.selection : Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
            .overlay {
                RoundedRectangle(cornerRadius: Theme.Radius.lg)
                    .strokeBorder(selected || hovering ? Theme.borderStrong : Theme.border)
            }
            .contentShape(RoundedRectangle(cornerRadius: Theme.Radius.lg))
    }
}

extension EnvironmentValues {
    /// Opens the Skills page on this skill; the pages smoke sets it to render the detail pane.
    @Entry var skillsPreviewSelection: String?
}
