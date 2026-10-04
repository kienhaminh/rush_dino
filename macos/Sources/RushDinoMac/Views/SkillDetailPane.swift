import RushDinoCore
import SwiftUI

/// One skill: what it is, the tools it uses and its instructions, read-only unless it is yours.
struct SkillDetailPane: View {
    @Bindable var store: AppStore
    let skill: SkillRecord
    var showsClose = false
    let select: (String) -> Void
    let close: () -> Void

    @State private var editing = false
    @State private var draft = ""
    @State private var saving = false
    @State private var confirmingDelete = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                header
                Text(skill.description)
                    .font(.system(size: Theme.secondary))
                    .lineSpacing(3)
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 8)
                actions
                facts
                instructions
                if !skill.isBuiltIn {
                    Button("Delete", role: .destructive) { confirmingDelete = true }
                        .buttonStyle(.ghost)
                        .controlSize(.small)
                        .padding(.top, 14)
                }
            }
            .padding(20)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .scrollIndicators(.never)
        .confirmationDialog("Delete \(skill.name)?", isPresented: $confirmingDelete, titleVisibility: .visible) {
            Button("Delete Skill", role: .destructive) {
                Task { if await store.deleteSkill(skill.name) { close() } }
            }
        } message: {
            Text("Its SKILL.md is removed from disk. This can’t be undone.")
        }
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(skill.name)
                .font(.system(size: 15, weight: .semibold, design: .monospaced))
                .textSelection(.enabled)
            if skill.isBuiltIn {
                LabPill(text: "Built-in")
            } else {
                TagLabel(text: "Yours", tone: .live)
            }
            Spacer(minLength: 8)
            if showsClose {
                Button(action: close) { Image(systemName: "xmark").font(.system(size: 11)) }
                    .buttonStyle(.icon)
                    .controlSize(.small)
                    .hoverHint("Close")
                    .accessibilityLabel("Close")
            }
        }
    }

    private var actions: some View {
        HStack(spacing: 8) {
            if skill.isBuiltIn {
                Button { Task { await duplicate() } } label: { Label("Duplicate to edit", systemImage: "plus.square.on.square") }
                    .buttonStyle(.secondary)
            } else {
                Button {
                    draft = skill.instructions
                    editing = true
                } label: { Label("Edit", systemImage: "pencil") }
                    .buttonStyle(.secondary)
                    .disabled(editing)
            }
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
            fact("Evals") {
                if let evals = skill.evals {
                    HStack(spacing: 4) {
                        Text(evalsSummary(evals))
                            .foregroundStyle(evals.lastRun?.status == "failed" ? Theme.danger : Theme.text)
                        if let run = evals.lastRun {
                            Text("·").foregroundStyle(Theme.textSubtle)
                            Button("See Experiments") { store.openExperiment(run.experimentId) }
                                .buttonStyle(.textLink)
                        }
                    }
                } else {
                    Text("No eval suite").foregroundStyle(Theme.textSubtle)
                }
            }
            fact("File") {
                Text(skill.path)
                    .font(.system(size: 11.5, design: .monospaced))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                Text(skill.isBuiltIn ? "Built in to RushDino. Duplicate it to change it." : "Created by you.")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
            }
        }
        .padding(.bottom, 18)
    }

    private func evalsSummary(_ evals: SkillEvals) -> String {
        let inputs = "\(evals.inputs) \(evals.inputs == 1 ? "input" : "inputs")"
        guard let run = evals.lastRun else { return "\(inputs) · never run" }
        let when = run.date.map { $0.formatted(.dateTime.day().month(.abbreviated)) }
        return ["\(inputs)", "last run \(run.status)", when].compactMap { $0 }.joined(separator: " · ")
    }

    private func fact<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Text(title)
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.textSubtle)
                .frame(width: 56, alignment: .leading)
            VStack(alignment: .leading, spacing: 3) { content() }
                .font(.system(size: 12.5))
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var instructions: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("Instructions").font(.system(size: 12.5, weight: .semibold))
                Spacer()
                Text(editing ? "Editing" : "Read-only")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
            }
            if editing {
                TextEditor(text: $draft)
                    .font(.system(size: 12, design: .monospaced))
                    .scrollContentBackground(.hidden)
                    .padding(8)
                    .frame(height: 300)
                    .background(Theme.fill, in: RoundedRectangle(cornerRadius: 10))
                    .disabled(saving)
                    .accessibilityLabel("Instructions of \(skill.name)")
                HStack(spacing: 6) {
                    Spacer()
                    Button("Cancel") { editing = false }
                        .buttonStyle(.ghost)
                    Button("Save") { Task { await save() } }
                        .buttonStyle(.primary)
                        .disabled(saving || draft == skill.instructions)
                }
                .controlSize(.small)
            } else {
                ScrollView {
                    Text(skill.instructions)
                        .font(.system(size: 12, design: .monospaced))
                        .lineSpacing(3)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 12)
                }
                .scrollIndicators(.never)
                .frame(maxHeight: 300)
                .fixedSize(horizontal: false, vertical: true)
                .background(Theme.fill, in: RoundedRectangle(cornerRadius: 10))
            }
        }
    }

    private func save() async {
        saving = true
        defer { saving = false }
        let updated = SkillRecord(
            name: skill.name, description: skill.description, instructions: draft, path: skill.path, tools: skill.tools
        )
        if await store.saveSkill(updated) { editing = false }
    }

    private func duplicate() async {
        let taken = Set(store.skills.map(\.name))
        var name = "\(skill.name)-copy"
        var number = 2
        while taken.contains(name) {
            name = "\(skill.name)-copy-\(number)"
            number += 1
        }
        let copy = SkillRecord(
            name: name, description: skill.description, instructions: skill.instructions, path: "", tools: skill.tools
        )
        if await store.saveSkill(copy) { select(name) }
    }
}
