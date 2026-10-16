import RushDinoCore
import SwiftUI

/// Right-hand panel of the chat pages: the main agent's own settings. What the sidebar already
/// lists (agents, projects, channels) is not repeated here.
struct DinoSettingsPanel: View {
    @Bindable var store: AppStore

    private static let tagLimit = 6

    var body: some View {
        VStack(spacing: 0) {
            Text("\(Mascot.name) settings")
                .font(.system(size: 13, weight: .semibold))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 18)
                .frame(height: RootView.headerHeight)
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    model
                    identity
                    capabilities
                    spend
                }
                .padding(.horizontal, 18)
                .padding(.top, 6)
                .padding(.bottom, 18)
            }
            .scrollIndicators(.never)
            .clipped()
        }
        .task { await store.loadDinoPanel() }
    }

    private func group<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(title)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(Theme.textSubtle)
                .frame(height: 16)
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func line(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 12.5))
            .foregroundStyle(Theme.textMuted)
            .lineLimit(2)
            .padding(.top, 1)
    }

    private var model: some View {
        group("Model") {
            HStack(spacing: 8) {
                if let profile = store.currentProfile {
                    Text(store.isAutoModel ? "Auto" : store.currentChatModel ?? profile.defaultModel)
                        .font(.system(size: 13.5, weight: .semibold))
                        .lineLimit(1)
                } else {
                    Text("Connect a provider").font(.system(size: 13.5, weight: .semibold))
                }
                Spacer(minLength: 8)
                Button(store.currentProfile == nil ? "Connect" : "Change") { store.openSettings(.providers) }
                    .buttonStyle(.textLink)
                    .font(.system(size: 12.5))
            }
            .padding(.top, 6)
            if store.autoModelUnavailable {
                line("Auto needs a TypeSafe key; the default model runs instead")
            } else if store.isAutoModel {
                line("Jev picks a model for each message")
            } else if let profile = store.currentProfile {
                line("\(profile.providerTitle) · \(profile.name)")
            }
        }
    }

    @ViewBuilder private var identity: some View {
        if !store.dinoFiles.isEmpty { identityFiles }
    }

    private var identityFiles: some View {
        group("Identity") {
            ForEach(store.dinoFiles) { item in
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 6) {
                        Text(item.kind.title).font(.system(size: 13.5, weight: .semibold))
                        Spacer(minLength: 8)
                        Text(item.kind.filename)
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(Theme.textMuted)
                        Button { store.dinoFileTarget = item.kind } label: {
                            Image(systemName: "pencil").font(.system(size: 11))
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
                .font(.system(size: 13.5, weight: .semibold))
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

    @ViewBuilder private var spend: some View {
        if let global = store.limitsToday?.global {
            group("Spend today") {
                Text(global.capUsd.map { "\(SpendFormat.usd(global.usedUsd)) / \(SpendFormat.usd($0))" } ?? SpendFormat.usd(global.usedUsd))
                    .font(.system(size: 13.5, weight: .semibold))
                    .monospacedDigit()
                    .padding(.top, 6)
                if let cap = global.capUsd, cap > 0 {
                    ProgressTrack(fraction: global.usedUsd / cap, exceeded: global.exceeded)
                        .padding(.top, 8)
                        .padding(.bottom, 4)
                    line("Daily cap")
                } else {
                    line("No daily cap set")
                }
            }
        }
    }
}

private struct ProgressTrack: View {
    let fraction: Double
    let exceeded: Bool

    var body: some View {
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                Capsule().fill(Theme.border)
                Capsule()
                    .fill(exceeded ? Theme.danger : Theme.accent)
                    .frame(width: geometry.size.width * min(max(fraction, 0), 1))
            }
        }
        .frame(height: 4)
        .accessibilityElement()
        .accessibilityLabel("Spent \(Int((fraction * 100).rounded())) percent of the daily cap")
    }
}

/// Header button for the Dino settings panel on the chat pages.
struct DinoPanelToggle: View {
    @Bindable var store: AppStore

    var body: some View {
        Button { store.dinoPanelVisible.toggle() } label: {
            Image(systemName: "sidebar.right")
                .font(.system(size: 14))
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
                    Text(kind.title).font(.system(size: 15, weight: .semibold))
                    Text("\(kind.filename) · \(kind.role)")
                        .font(.system(size: 11, design: .monospaced))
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
            Rectangle().fill(Theme.border).frame(height: 1)
            if editing {
                MemoryEditor(text: $draft, isEditable: !saving, label: "Edit \(kind.filename)")
            } else {
                ScrollView {
                    Text(text.isEmpty ? "Not written yet." : text)
                        .font(.system(size: 13, design: .monospaced))
                        .lineSpacing(4)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 24)
                        .padding(.vertical, 20)
                }
                .scrollIndicators(.never)
            }
            Rectangle().fill(Theme.border).frame(height: 1)
            Text(editing ? "Changes apply after conversation compaction or a context reset." : "Read-only view. Edit to change how \(Mascot.name) behaves.")
                .font(.system(size: 12))
                .foregroundStyle(Theme.textSubtle)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 20)
                .padding(.vertical, 12)
        }
        .frame(width: 600, height: 520)
        .background(Theme.surface)
    }

    private func save() {
        saving = true
        Task {
            if await store.saveDinoFile(kind, content: draft) { editing = false }
            saving = false
        }
    }
}
