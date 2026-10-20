import RushDinoCore
import SwiftUI

/// The Learning page is the dream journal: changes within one Project apply with Undo, changes
/// that reach Main, the team or every Project wait for Approve or Reject, behavior changes come
/// first and housekeeping is collapsed, beside the user's pinned instructions, which only the
/// user edits or removes (ADR 0035).
struct LearningView: View {
    @Bindable var store: AppStore
    @State private var list: PinnedInstructionList?
    @State private var journal: DreamJournal?
    @State private var deciding: String?
    @State private var dreaming = false
    @State private var error: String?
    @State private var editing: PinnedInstruction?
    @State private var removing: PinnedInstruction?
    @State private var showsHousekeeping = false

    private var projectNames: [String: String] {
        Dictionary(store.projects.map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
    }

    private var groups: [PinnedInstructionGroup] {
        list?.groups(projectNames: projectNames) ?? []
    }

    var body: some View {
        VStack(spacing: 0) {
            if let error {
                ErrorBanner(message: error) { self.error = nil }
            }
            HStack {
                Spacer()
                Button(dreaming ? "Dreaming…" : "Dream now") { Task { await dream() } }
                    .buttonStyle(.labSoft)
                    .disabled(dreaming || store.api == nil)
                    .hoverHint("Review recent conversations now instead of waiting for the night")
            }
            .padding(EdgeInsets(top: 12, leading: 26, bottom: 0, trailing: 28))
            if groups.isEmpty && isJournalEmpty {
                LabEmptyState(
                    symbol: "sparkles",
                    title: "Nothing learned yet",
                    message: "Instructions you give RushDino to keep following, and changes it makes to its memory and guidance, will appear here."
                )
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        if let journal, !journal.proposals.isEmpty {
                            journalSection(
                                "Proposed changes",
                                caption: "These changes reach Main, the team or every Project, so nothing changes until you approve them. Unanswered ones expire as not now.",
                                entries: journal.proposals,
                                decidable: true
                            )
                        }
                        if let journal, !journal.waiting.isEmpty {
                            journalSection(
                                "Waiting for another example",
                                caption: "Guidance is tested on an example it was not written from, so it waits for a second one.",
                                entries: journal.waiting,
                                decidable: false
                            )
                        }
                        if !groups.isEmpty {
                            LabSectionHeading(title: "Pinned instructions", detail: "\(list?.pins.count ?? 0)")
                            Text("Your instructions, quoted as you said them. RushDino follows them until you change them.")
                                .font(.system(size: Theme.secondary))
                                .foregroundStyle(Theme.textSubtle)
                                .padding(.bottom, 12)
                            ForEach(groups) { group in
                                PinGroupSection(
                                    group: group,
                                    projectNames: projectNames,
                                    edit: { editing = $0 },
                                    remove: { removing = $0 }
                                )
                            }
                        }
                        if let journal, !journal.behavior.isEmpty {
                            journalSection(
                                "Changes",
                                caption: "What dreams applied and what you decided. Undo puts a change back and tells RushDino why.",
                                entries: Array(journal.behavior.prefix(30)),
                                decidable: false
                            )
                        }
                        if let journal, !journal.housekeeping.isEmpty {
                            DisclosureGroup(isExpanded: $showsHousekeeping) {
                                VStack(alignment: .leading, spacing: 6) {
                                    ForEach(journal.housekeeping.prefix(30)) { entry in row(entry, decidable: false) }
                                }
                                .padding(.top, 6)
                            } label: {
                                LabSectionHeading(title: "Housekeeping", detail: "\(journal.housekeeping.count)")
                            }
                            .padding(.bottom, 12)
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

    private var isJournalEmpty: Bool {
        guard let journal else { return true }
        return journal.proposals.isEmpty && journal.waiting.isEmpty && journal.behavior.isEmpty
            && journal.housekeeping.isEmpty
    }

    private func journalSection(
        _ title: String, caption: String, entries: [JournalEntry], decidable: Bool
    ) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            LabSectionHeading(title: title, detail: "\(entries.count)")
            Text(caption)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textSubtle)
                .padding(.bottom, 6)
            ForEach(entries) { entry in row(entry, decidable: decidable) }
        }
        .padding(.bottom, 12)
    }

    private func row(_ entry: JournalEntry, decidable: Bool) -> some View {
        JournalRow(
            entry: entry,
            decidable: decidable,
            busy: deciding == entry.id,
            approve: { Task { await approve(entry.change) } },
            reject: { reason in Task { await reject(entry.change, reason: reason) } },
            undo: { reason in Task { await undo(entry.change, reason: reason) } }
        )
    }

    private func load() async {
        guard let api = store.api else { return }
        do {
            list = try await api.pinnedInstructions()
            journal = try await api.dreamJournal()
            error = nil
        } catch {
            guard !Task.isCancelled else { return }
            self.error = "Learning could not be loaded. \(error.localizedDescription)"
        }
    }

    private func approve(_ change: DreamChange) async {
        guard let api = store.api else { return }
        deciding = change.id
        defer { deciding = nil }
        do {
            try await api.approveDreamChange(change)
            await load()
        } catch {
            self.error = "The change could not be approved. \(error.localizedDescription)"
            await load()
        }
    }

    private func reject(_ change: DreamChange, reason: DreamRejection) async {
        guard let api = store.api else { return }
        deciding = change.id
        defer { deciding = nil }
        do {
            try await api.rejectDreamChange(change, reason: reason)
            await load()
        } catch {
            self.error = "The change could not be rejected. \(error.localizedDescription)"
        }
    }

    private func undo(_ change: DreamChange, reason: DreamRejection) async {
        guard let api = store.api else { return }
        deciding = change.id
        defer { deciding = nil }
        do {
            try await api.undoDreamChange(change, reason: reason)
            await load()
        } catch {
            self.error = "The change could not be undone. \(error.localizedDescription)"
            await load()
        }
    }

    /// Starts a dream, or follows the one already running, and reloads the journal when it ends.
    private func dream() async {
        guard let api = store.api else { return }
        dreaming = true
        defer { dreaming = false }
        let id: String?
        do {
            id = try await api.startDream()
        } catch {
            self.error = "A dream could not start. \(error.localizedDescription)"
            return
        }
        do {
            if let id {
                while try await api.isDreamRunning(id) {
                    try await Task.sleep(for: .seconds(2))
                }
            }
        } catch {
            guard !Task.isCancelled else { return }
            self.error = "The dream's progress could not be read. \(error.localizedDescription)"
        }
        await load()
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
    let projectNames: [String: String]
    let edit: (PinnedInstruction) -> Void
    let remove: (PinnedInstruction) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(group.title)
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(Theme.textSubtle)
            ForEach(group.pins) { pin in
                PinRow(pin: pin, projectNames: projectNames, edit: { edit(pin) }, remove: { remove(pin) })
            }
        }
        .padding(.bottom, 18)
    }
}

private struct PinRow: View {
    let pin: PinnedInstruction
    let projectNames: [String: String]
    let edit: () -> Void
    let remove: () -> Void

    private var overBudgetHint: String {
        let shorten = "Newer pins use the budget. Shorten or remove some to send this one."
        return pin.projectId == nil
            ? shorten + " In a Project, its own pins use the budget first." : shorten
    }

    private var crowdedOutHint: String {
        let names = pin.crowdedOutIn.map { projectNames[$0] ?? "Unknown Project" }.sorted()
        return "Not sent in \(names.joined(separator: ", ")): their own pins use the budget first."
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
                    } else if !pin.crowdedOutIn.isEmpty {
                        Label("Not sent in some Projects", systemImage: "exclamationmark.triangle")
                            .foregroundStyle(Theme.attention)
                            .hoverHint(crowdedOutHint)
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

/// One journal entry: what changes, the wording, for a proposal Approve and Reject, and for an
/// applied change Undo with a reason.
private struct JournalRow: View {
    let entry: JournalEntry
    let decidable: Bool
    let busy: Bool
    let approve: () -> Void
    let reject: (DreamRejection) -> Void
    let undo: (DreamRejection) -> Void

    private var status: String? {
        switch entry.change.status {
        case "approved": "Approved"
        case "rejected": "Rejected"
        case "expired": "Expired"
        case "undone": "Undone"
        case "dropped": "Dropped"
        case "applied": "Applied"
        default: nil
        }
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    Text(entry.title).font(.system(size: 11.5, weight: .medium))
                    if let status { Text(status) }
                }
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textSubtle)
                Text(entry.text)
                    .font(.system(size: Theme.body))
                    .foregroundStyle(Theme.text)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                if let replaces = entry.replaces {
                    Text("Was: \(replaces)")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textSubtle)
                        .strikethrough()
                }
                if let note = entry.note {
                    Text(note)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(entry.change.status == "dropped" ? Theme.attention : Theme.textSubtle)
                }
                if let effect = entry.effect {
                    Label(effect, systemImage: "chart.bar")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textSubtle)
                }
                ForEach(entry.cases, id: \.self) { item in
                    Label(
                        "\(item.applies ? "Applies to" : "Not for"): \(item.episode)",
                        systemImage: item.applies ? "checkmark" : "xmark"
                    )
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
                }
            }
            Spacer(minLength: 12)
            if decidable {
                Button("Approve", action: approve)
                    .buttonStyle(.labSoft)
                    .disabled(busy)
                Menu("Reject") {
                    ForEach(DreamRejection.allCases, id: \.self) { reason in
                        Button(reason.title) { reject(reason) }
                    }
                }
                .menuStyle(.borderlessButton)
                .fixedSize()
                .disabled(busy)
            } else if entry.change.isUndoable {
                Menu("Undo") {
                    ForEach(DreamRejection.allCases, id: \.self) { reason in
                        Button(reason.title) { undo(reason) }
                    }
                }
                .menuStyle(.borderlessButton)
                .fixedSize()
                .disabled(busy)
                .hoverHint("Put it back as it was, and say why")
            }
        }
        .padding(12)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.border))
    }
}
