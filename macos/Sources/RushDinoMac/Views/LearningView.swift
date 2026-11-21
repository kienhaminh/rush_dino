import RushDinoCore
import SwiftUI

/// The Learning page is a read-only dream journal: proposals waiting for a decision, what dreams
/// applied, behavior changes first and housekeeping collapsed, beside the user's pinned
/// instructions, which only the user edits or removes (ADR 0035). Dreams run on their schedule.
struct LearningView: View {
    @Bindable var store: AppStore
    @State private var list: PinnedInstructionList?
    @State private var journal: DreamJournal?
    @State private var error: String?
    @State private var editing: PinnedInstruction?
    @State private var removing: PinnedInstruction?
    @State private var showsHousekeeping = false

    private var pins: [PinnedInstruction] { list?.pins ?? [] }

    var body: some View {
        VStack(spacing: 0) {
            if let error {
                ErrorBanner(message: error) { self.error = nil }
            }
            if pins.isEmpty && isJournalEmpty {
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
                                caption: "These changes reach Main or the team, so nothing changes until they are approved. Unanswered ones expire as not now.",
                                entries: journal.proposals
                            )
                        }
                        if let journal, !journal.waiting.isEmpty {
                            journalSection(
                                "Waiting for another example",
                                caption: "Guidance is tested on an example it was not written from, so it waits for a second one.",
                                entries: journal.waiting
                            )
                        }
                        if !pins.isEmpty {
                            LabSectionHeading(title: "Pinned instructions", detail: "\(list?.pins.count ?? 0)")
                            Text("Your instructions, quoted as you said them. RushDino follows them until you change them.")
                                .font(.system(size: Theme.secondary))
                                .foregroundStyle(Theme.textSubtle)
                                .padding(.bottom, 12)
                            VStack(alignment: .leading, spacing: 6) {
                                ForEach(pins) { pin in
                                    PinRow(pin: pin, edit: { editing = pin }, remove: { removing = pin })
                                }
                            }
                            .padding(.bottom, 18)
                        }
                        if let journal, !journal.behavior.isEmpty {
                            journalSection(
                                "Changes",
                                caption: "What dreams applied and what was decided.",
                                entries: Array(journal.behavior.prefix(30))
                            )
                        }
                        if let journal, !journal.housekeeping.isEmpty {
                            DisclosureGroup(isExpanded: $showsHousekeeping) {
                                VStack(alignment: .leading, spacing: 6) {
                                    ForEach(journal.housekeeping.prefix(30)) { JournalRow(entry: $0) }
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

    private func journalSection(_ title: String, caption: String, entries: [JournalEntry]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            LabSectionHeading(title: title, detail: "\(entries.count)")
            Text(caption)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textSubtle)
                .padding(.bottom, 6)
            ForEach(entries) { JournalRow(entry: $0) }
        }
        .padding(.bottom, 12)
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

private struct PinRow: View {
    let pin: PinnedInstruction
    let edit: () -> Void
    let remove: () -> Void

    private let overBudgetHint = "Newer pins use the budget. Shorten or remove some to send this one."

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
                        Label("Over budget, not sent", systemImage: "exclamationmark.triangle")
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

/// One journal entry: what changes, its wording, status and evidence.
private struct JournalRow: View {
    let entry: JournalEntry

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
            Spacer(minLength: 0)
        }
        .padding(12)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.border))
    }
}
