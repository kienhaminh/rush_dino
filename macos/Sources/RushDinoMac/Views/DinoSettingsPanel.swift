import RushDinoCore
import SwiftUI

/// Right-hand panel of the chat pages: the main agent's own settings. What the sidebar already
/// lists (agents) is not repeated here.
struct DinoSettingsPanel: View {
    @Bindable var store: AppStore

    private static let tagLimit = 6

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    VStack(spacing: 8) {
                        MascotAvatar(size: 56, animated: false)
                            .frame(width: 56, height: 56)
                        Text(Mascot.name).font(.ui(Theme.headline, .medium))
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.top, 36)
                    .accessibilityElement(children: .combine)
                    .accessibilityLabel("\(Mascot.name) settings")
                    model
                    identity
                    capabilities
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 18)
            }
            .scrollIndicators(.never)
            .clipped()
        }
        .task { await store.loadDinoPanel() }
    }

    private func group<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.ui(Theme.secondary))
                .foregroundStyle(Theme.textSubtle)
                .padding(.leading, 2)
            VStack(alignment: .leading, spacing: 0) { content() }
                .padding(.horizontal, 12)
                .padding(.top, 4)
                .padding(.bottom, 12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .card()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func line(_ text: String) -> some View {
        Text(text)
            .font(.ui(12.5))
            .foregroundStyle(Theme.textMuted)
            .lineLimit(2)
            .padding(.top, 1)
    }

    /// The model that answered the last message; the harness picks it, so there is nothing to choose.
    private var model: some View {
        group("Model") {
            HStack(spacing: 8) {
                Text(modelTitle)
                    .font(.ui(Theme.body, .medium))
                    .lineLimit(1)
                Spacer(minLength: 8)
                Button(store.needsProviderConnection ? "Connect" : "Providers") { store.openSettings(.providers) }
                    .buttonStyle(.textLink)
                    .font(.ui(12.5))
            }
            .padding(.top, 6)
            if !store.needsProviderConnection, store.latestMetrics != nil {
                line("Answered your last message")
            }
        }
    }

    private var modelTitle: String {
        if store.needsProviderConnection { return "Connect a provider" }
        return store.latestMetrics?.model ?? "Default model"
    }

    @ViewBuilder private var identity: some View {
        if !store.dinoFiles.isEmpty { identityFiles }
    }

    private var identityFiles: some View {
        group("Identity") {
            ForEach(store.dinoFiles) { item in
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 6) {
                        Text(item.kind.title).font(.ui(Theme.body, .medium))
                        Spacer(minLength: 8)
                        Text(item.kind.filename)
                            .font(.mono(11.5))
                            .foregroundStyle(Theme.textMuted)
                        Button { store.dinoFileTarget = item.kind } label: {
                            Image(systemName: "pencil").font(.ui(11))
                        }
                        .buttonStyle(.icon)
                        .controlSize(.small)
                        .hoverHint("View or edit")
                        .accessibilityLabel("View or edit \(item.kind.filename)")
                    }
                    line(item.summary)
                }
                .padding(.top, 10)
            }
        }
    }

    @ViewBuilder private var capabilities: some View {
        if !store.registeredTools.isEmpty || !store.skills.isEmpty { capabilitySummary }
    }

    private var capabilitySummary: some View {
        group("Capabilities") {
            Text("\(store.registeredTools.count) tools · \(store.skills.count) skills")
                .font(.ui(Theme.body, .medium))
                .padding(.top, 6)
            if !store.skills.isEmpty {
                FlowRow(spacing: 6) {
                    ForEach(store.skills.prefix(Self.tagLimit)) { ChipLabel(text: $0.name) }
                    if store.skills.count > Self.tagLimit {
                        Button { store.loadDestination(.skills) } label: {
                            ChipLabel(text: "+\(store.skills.count - Self.tagLimit) more")
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Show all \(store.skills.count) skills")
                    }
                }
                .padding(.top, 8)
            }
        }
    }
}

/// Header button for the Dino settings panel on the chat pages.
struct DinoPanelToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button { store.dinoPanelVisible.toggle() } label: {
            Image(systemName: "sidebar.right")
                .font(.ui(14))
                .frame(width: 26, height: 26)
        }
        .buttonStyle(WindowNavigationButtonStyle(isSelected: store.dinoPanelVisible))
        .frame(width: RootView.headerHeight, height: RootView.headerHeight)
        .help("Toggle \(Mascot.name) settings (⌥⌘0)")
        .accessibilityLabel("\(Mascot.name) settings")
        .accessibilityValue(store.dinoPanelVisible ? "Shown" : "Hidden")
    }
}

/// One of Dino's files, read-only until Edit.
struct DinoFileSheet: View {
    @Bindable var store: AppStore
    let kind: DinoFile.Kind
    @State private var editing = false
    @State private var draft = ""
    @State private var saving = false
    @Environment(\.dismiss) private var dismiss

    private var text: String { store.dinoFiles.first { $0.kind == kind }?.file.content ?? "" }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(kind.title).font(.ui(15, .semibold))
                    Text("\(kind.filename) · \(kind.role)")
                        .font(.mono(11))
                        .foregroundStyle(Theme.textMuted)
                }
                Spacer(minLength: 12)
                if editing {
                    Button("Cancel") { editing = false }
                        .buttonStyle(.ghost)
                    Button("Save", action: save)
                        .buttonStyle(.primary)
                        .disabled(saving || draft == text)
                } else {
                    Button("Edit") {
                        draft = text
                        editing = true
                    }
                    .buttonStyle(.secondary)
                    Button("Done") { dismiss() }
                        .buttonStyle(.secondary)
                }
            }
            .padding(20)
            Rectangle().fill(Theme.hair).frame(height: 1)
            if editing {
                MemoryEditor(text: $draft, isEditable: !saving, label: "Edit \(kind.filename)")
            } else {
                ScrollView {
                    Text(text.isEmpty ? "Not written yet." : text)
                        .font(.mono(13))
                        .lineSpacing(4)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 24)
                        .padding(.vertical, 20)
                }
                .scrollIndicators(.never)
            }
            Rectangle().fill(Theme.hair).frame(height: 1)
            Text(editing ? "Changes apply after conversation compaction or a context reset." : "Read-only view. Edit to change how \(Mascot.name) behaves.")
                .font(.ui(12))
                .foregroundStyle(Theme.textSubtle)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 20)
                .padding(.vertical, 12)
        }
        .frame(width: 600, height: 520)
        .background(Theme.raised)
    }

    private func save() {
        saving = true
        Task {
            if await store.saveDinoFile(kind, content: draft) { editing = false }
            saving = false
        }
    }
}
