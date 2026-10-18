import RushDinoCore
import SwiftUI

/// The Learning page lists the user's pinned instructions, which only the user edits or removes;
/// Dreaming's changes will join them (ADR 0035).
struct LearningView: View {
    @Bindable var store: AppStore
    @State private var list: PinnedInstructionList?
    @State private var error: String?
    @State private var editing: PinnedInstruction?
    @State private var removing: PinnedInstruction?

    private var groups: [PinnedInstructionGroup] {
        let names = Dictionary(store.projects.map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
        return list?.groups(projectNames: names) ?? []
    }

    var body: some View {
        VStack(spacing: 0) {
            if let error {
                ErrorBanner(message: error) { self.error = nil }
            }
            if groups.isEmpty {
                LabEmptyState(
                    symbol: "sparkles",
                    title: "Nothing learned yet",
                    message: "Instructions you give RushDino to keep following, and changes it makes to its memory and guidance, will appear here."
                )
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        LabSectionHeading(title: "Pinned instructions", detail: "\(list?.pins.count ?? 0)")
                        Text("Your instructions, quoted as you said them. RushDino follows them until you change them.")
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.textSubtle)
                            .padding(.bottom, 12)
                        ForEach(groups) { group in
                            PinGroupSection(group: group, edit: { editing = $0 }, remove: { removing = $0 })
                        }
                    }
                    .padding(EdgeInsets(top: 8, leading: 26, bottom: 80, trailing: 28))
                    .frame(maxWidth: 760, alignment: .leading)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Theme.canvas)
        .task { await load() }
        .sheet(item: $editing) { pin in
            PinEditor(pin: pin) { text in await save(pin, text: text) }
        }
        .confirmationDialog(
            "Remove this pinned instruction?",
            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            titleVisibility: .visible,
            presenting: removing
        ) { pin in
            Button("Remove", role: .destructive) { Task { await remove(pin) } }
        } message: { _ in
            Text("RushDino stops following it from the next message.")
        }
    }

    private func load() async {
        guard let api = store.api else { return }
        do {
            list = try await api.pinnedInstructions()
            error = nil
        } catch {
            guard !Task.isCancelled else { return }
            self.error = "Pinned instructions could not be loaded. \(error.localizedDescription)"
        }
    }

    /// Saves `text` and returns whether the server took it.
    private func save(_ pin: PinnedInstruction, text: String) async -> Bool {
        guard let api = store.api else { return false }
        do {
            try await api.editPinnedInstruction(id: pin.id, text: text)
            await load()
            return true
        } catch {
            self.error = "The instruction could not be saved. \(error.localizedDescription)"
            return false
        }
    }

    private func remove(_ pin: PinnedInstruction) async {
        guard let api = store.api else { return }
        do {
            try await api.removePinnedInstruction(id: pin.id)
            await load()
        } catch {
            self.error = "The instruction could not be removed. \(error.localizedDescription)"
        }
        removing = nil
    }
}

private struct PinGroupSection: View {
    let group: PinnedInstructionGroup
    let edit: (PinnedInstruction) -> Void
    let remove: (PinnedInstruction) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(group.title)
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(Theme.textSubtle)
            ForEach(group.pins) { pin in
                PinRow(pin: pin, edit: { edit(pin) }, remove: { remove(pin) })
            }
        }
        .padding(.bottom, 18)
    }
}

private struct PinRow: View {
    let pin: PinnedInstruction
    let edit: () -> Void
    let remove: () -> Void

    private var overBudgetHint: String {
        let shorten = "Newer pins use the budget. Shorten or remove some to send this one."
        return pin.projectId == nil
            ? shorten + " In a Project, its own pins use the budget first." : shorten
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            VStack(alignment: .leading, spacing: 4) {
                Text(pin.text)
                    .font(.system(size: Theme.body))
                    .foregroundStyle(Theme.text)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    Text(pin.attribute)
                    if !pin.delivered {
                        Label(
                            pin.projectId == nil ? "Over budget in Main, not sent" : "Over budget, not sent",
                            systemImage: "exclamationmark.triangle"
                        )
                        .foregroundStyle(Theme.attention)
                        .hoverHint(overBudgetHint)
                    }
                }
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textSubtle)
            }
            Spacer(minLength: 12)
            Button(action: edit) { Image(systemName: "pencil") }
                .buttonStyle(.icon)
                .hoverHint("Edit")
            Button(action: remove) { Image(systemName: "trash") }
                .buttonStyle(.icon)
                .hoverHint("Remove")
        }
        .padding(12)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.border))
    }
}

private struct PinEditor: View {
    let pin: PinnedInstruction
    let save: (String) async -> Bool
    @State private var text: String
    @State private var saving = false
    @Environment(\.dismiss) private var dismiss

    init(pin: PinnedInstruction, save: @escaping (String) async -> Bool) {
        self.pin = pin
        self.save = save
        _text = State(initialValue: pin.text)
    }

    private var trimmed: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Edit pinned instruction")
                .font(.system(size: 15, weight: .semibold))
            TextEditor(text: $text)
                .font(.system(size: Theme.body))
                .frame(minHeight: 90)
                .padding(6)
                .background(Theme.sunken, in: RoundedRectangle(cornerRadius: 6))
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Save") {
                    saving = true
                    Task {
                        if await save(trimmed) { dismiss() }
                        saving = false
                    }
                }
                .buttonStyle(.primary)
                .keyboardShortcut(.defaultAction)
                .disabled(trimmed.isEmpty || trimmed == pin.text || saving)
            }
        }
        .padding(20)
        .frame(width: 440)
    }
}
