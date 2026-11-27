import RushDinoCore
import SwiftUI

/// One skill: what it is, the tools it uses and its instructions. Brain is read-only
/// (docs/features/memory.md): a change goes through Dino.
struct SkillDetailPane: View {
    @Bindable var store: AppStore
    let skill: SkillRecord
    var showsClose = false
    let close: () -> Void

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                header
                Text(skill.description)
                    .font(.ui(Theme.secondary))
                    .lineSpacing(3)
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 8)
                actions
                facts
                instructions
            }
            .padding(20)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .scrollIndicators(.never)
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(skill.name)
                .font(.mono(15, .semibold))
                .textSelection(.enabled)
            if skill.isBuiltIn {
                LabPill(text: "Built-in")
            } else {
                TagLabel(text: "Yours", tone: .live)
            }
            Spacer(minLength: 8)
            if showsClose {
                Button(action: close) { Image(systemName: "xmark").font(.ui(11)) }
                    .buttonStyle(.icon)
                    .controlSize(.small)
                    .hoverHint("Close")
                    .accessibilityLabel("Close")
            }
        }
    }

    private var actions: some View {
        HStack(spacing: 8) {
            Button { store.askDino("I want to improve the “\(skill.name)” skill.") } label: {
                Label("Ask \(Mascot.name) to improve…", systemImage: "sparkles")
            }
            .buttonStyle(.secondary)
        }
        .controlSize(.small)
        .padding(.top, 14)
        .padding(.bottom, 18)
    }

    private var facts: some View {
        VStack(alignment: .leading, spacing: 14) {
            fact("Tools") {
                if skill.tools.isEmpty {
                    Text("Uses the agent’s own tools").foregroundStyle(Theme.textSubtle)
                } else {
                    FlowRow(spacing: 5) { ForEach(skill.tools, id: \.self) { HerdTag(text: $0) } }
                }
            }
            fact("Used by") {
                if skill.usedBy.isEmpty {
                    Text("No teammate has it yet. \(Mascot.name) can use any skill.").foregroundStyle(Theme.textSubtle)
                } else {
                    FlowRow(spacing: 5) {
                        ForEach(skill.usedBy) { user in
                            Button { store.openAgent(user.id) } label: { HerdTag(text: user.name, symbol: "person") }
                                .buttonStyle(.plain)
                                .accessibilityLabel("Open \(user.name)")
                        }
                    }
                }
            }
            fact("File") {
                Text(skill.path)
                    .font(.mono(11.5))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                Text(skill.isBuiltIn ? "Built in to RushDino." : "Created by you.")
                    .font(.ui(12))
                    .foregroundStyle(Theme.textSubtle)
            }
        }
        .padding(.bottom, 18)
    }

    private func fact<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Text(title)
                .font(.ui(12.5))
                .foregroundStyle(Theme.textSubtle)
                .frame(width: 56, alignment: .leading)
            VStack(alignment: .leading, spacing: 3) { content() }
                .font(.ui(12.5))
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var instructions: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Instructions").font(.ui(12.5, .medium))
            ScrollView {
                Text(skill.instructions)
                    .font(.mono(12))
                    .lineSpacing(3)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
            }
            .scrollIndicators(.never)
            .frame(maxHeight: 300)
            .fixedSize(horizontal: false, vertical: true)
            .background(Theme.item, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        }
    }
}
