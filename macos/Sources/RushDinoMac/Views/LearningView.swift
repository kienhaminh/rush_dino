import RushDinoCore
import SwiftUI

/// Brain's Rules & Pins tab: the user's pinned instructions, read-only (docs/features/memory.md).
/// The Dreamer maintains them; the operator changes one by telling Main.
struct PinsView: View {
    @Bindable var store: AppStore
    @State private var list: PinnedInstructionList?
    @State private var error: String?

    private var pins: [PinnedInstruction] { list?.pins ?? [] }

    var body: some View {
        VStack(spacing: 0) {
            if let error {
                ErrorBanner(message: error) { self.error = nil }
            }
            if pins.isEmpty {
                LabEmptyState(
                    symbol: "pin",
                    title: "No pinned instructions",
                    message: "Tell \(Mascot.name) what to keep doing, and it is pinned here in your words."
                )
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        LabSectionHeading(title: "Pinned instructions", detail: "\(pins.count)")
                        Text("Your instructions, quoted as you said them. RushDino follows them; tell \(Mascot.name) to change one.")
                            .font(.ui(Theme.secondary))
                            .foregroundStyle(Theme.textSubtle)
                            .padding(.bottom, 12)
                        VStack(alignment: .leading, spacing: 6) {
                            ForEach(pins) { PinRow(pin: $0) }
                        }
                    }
                    .padding(EdgeInsets(top: 8, leading: 28, bottom: 80, trailing: 28))
                    .frame(maxWidth: 760, alignment: .leading)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task { await load() }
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
}

/// Brain's Dreams tab: the read-only dream journal. Proposals and examples waiting for a second case
/// first, then what dreams applied, with housekeeping collapsed. Dreams run on their schedule.
struct DreamsView: View {
    @Bindable var store: AppStore
    @State private var journal: DreamJournal?
    @State private var error: String?
    @State private var showsHousekeeping = false

    var body: some View {
        VStack(spacing: 0) {
            if let error {
                ErrorBanner(message: error) { self.error = nil }
            }
            if journal.map(isEmpty) ?? true {
                LabEmptyState(
                    symbol: "moon",
                    title: "No dreams yet",
                    message: "Changes dreams make to memory and guidance will appear here."
                )
            } else if let journal {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        if !journal.proposals.isEmpty {
                            journalSection(
                                "Proposed changes",
                                caption: "These changes reach Main or the team, so nothing changes until they are approved. Unanswered ones expire as not now.",
                                entries: journal.proposals
                            )
                        }
                        if !journal.waiting.isEmpty {
                            journalSection(
                                "Waiting for another example",
                                caption: "Guidance is tested on an example it was not written from, so it waits for a second one.",
                                entries: journal.waiting
                            )
                        }
                        if !journal.behavior.isEmpty {
                            journalSection(
                                "Changes",
                                caption: "What dreams applied and what was decided.",
                                entries: Array(journal.behavior.prefix(30))
                            )
                        }
                        if !journal.housekeeping.isEmpty {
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
                    .padding(EdgeInsets(top: 8, leading: 28, bottom: 80, trailing: 28))
                    .frame(maxWidth: 760, alignment: .leading)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task { await load() }
    }

    private func isEmpty(_ journal: DreamJournal) -> Bool {
        journal.proposals.isEmpty && journal.waiting.isEmpty && journal.behavior.isEmpty && journal.housekeeping.isEmpty
    }

    private func journalSection(_ title: String, caption: String, entries: [JournalEntry]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            LabSectionHeading(title: title, detail: "\(entries.count)")
            Text(caption)
                .font(.ui(Theme.secondary))
                .foregroundStyle(Theme.textSubtle)
                .padding(.bottom, 6)
            ForEach(entries) { JournalRow(entry: $0) }
        }
        .padding(.bottom, 12)
    }

    private func load() async {
        guard let api = store.api else { return }
        do {
            journal = try await api.dreamJournal()
            error = nil
        } catch {
            guard !Task.isCancelled else { return }
            self.error = "Dreams could not be loaded. \(error.localizedDescription)"
        }
    }
}

private struct PinRow: View {
    let pin: PinnedInstruction

    private let overBudgetHint = "Newer pins use the budget, so this one is not sent."

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(pin.text)
                .font(.ui(Theme.body))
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
            .font(.ui(Theme.secondary))
            .foregroundStyle(Theme.textSubtle)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(12)
        .card()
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
                    Text(entry.title).font(.ui(12, .medium))
                    if let status { Text(status) }
                }
                .font(.ui(Theme.secondary))
                .foregroundStyle(Theme.textSubtle)
                Text(entry.text)
                    .font(.ui(Theme.body))
                    .foregroundStyle(Theme.text)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                if let replaces = entry.replaces {
                    Text("Was: \(replaces)")
                        .font(.ui(Theme.secondary))
                        .foregroundStyle(Theme.textSubtle)
                        .strikethrough()
                }
                if let note = entry.note {
                    Text(note)
                        .font(.ui(Theme.secondary))
                        .foregroundStyle(entry.change.status == "dropped" ? Theme.attention : Theme.textSubtle)
                }
                if let effect = entry.effect {
                    Label(effect, systemImage: "chart.bar")
                        .font(.ui(Theme.secondary))
                        .foregroundStyle(Theme.textSubtle)
                }
                ForEach(entry.cases, id: \.self) { item in
                    Label(
                        "\(item.applies ? "Applies to" : "Not for"): \(item.episode)",
                        systemImage: item.applies ? "checkmark" : "xmark"
                    )
                    .font(.ui(Theme.secondary))
                    .foregroundStyle(Theme.textSubtle)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(12)
        .card()
    }
}
