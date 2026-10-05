import RushDinoCore
import SwiftUI

struct OpenRouterProfilesSection: View {
    @Bindable var store: AppStore
    @State private var showingAddProfile = false
    @State private var profileToRemove: ProviderProfileSummary?
    @State private var syncResults: [String: ProviderCatalogSync] = [:]
    @State private var syncingProfiles: Set<String> = []

    private var profiles: [ProviderProfileSummary] {
        store.profiles.filter { $0.providerKind == ProviderKind.openrouter.rawValue }
    }

    var body: some View {
        SettingsGroup(
            title: "OpenRouter",
            footer: "Profile keys are stored in credentials.toml. OpenRouter’s model catalog loads automatically and is available in the chat model picker."
        ) {
            if profiles.isEmpty {
                SettingsRow(
                    label: "OpenRouter profile",
                    detail: "Connect an OpenRouter API key to use models from its catalog.",
                    status: StatusLine(dot: .idle, text: "Not configured")
                ) {
                    Button("Add profile…") { showingAddProfile = true }
                        .buttonStyle(.settings(.tint))
                }
            } else {
                ForEach(profiles) { profile in
                    profileRow(profile)
                }
                SettingsRow(label: "Add another profile") {
                    Button("Add profile…") { showingAddProfile = true }
                        .buttonStyle(.settings(.soft))
                }
            }
        }
        .sheet(isPresented: $showingAddProfile) {
            OpenRouterProfileSheet(store: store)
        }
        .confirmationDialog(
            "Remove \(profileToRemove?.name ?? "OpenRouter profile")?",
            isPresented: Binding(
                get: { profileToRemove != nil },
                set: { if !$0 { profileToRemove = nil } }
            ),
            titleVisibility: .visible
        ) {
            if let profileToRemove {
                Button("Remove Profile", role: .destructive) {
                    Task { _ = await store.deleteOpenRouterProfile(id: profileToRemove.id) }
                    self.profileToRemove = nil
                }
            }
            Button("Cancel", role: .cancel) { profileToRemove = nil }
        } message: {
            Text("The profile’s saved API key will also be removed.")
        }
    }

    private func profileRow(_ profile: ProviderProfileSummary) -> some View {
        let catalog = store.availableModels[profile.id]
        let models = profile.modelOptions(catalog: catalog)
        let selected = store.defaultProfileID == profile.id
        let syncResult = syncResults[profile.id]
        let sourceStatus: String
        if let syncResult {
            switch syncResult.source {
            case "openrouter_api": sourceStatus = "Live catalog"
            case "cached_catalog": sourceStatus = "Cached catalog"
            default: sourceStatus = "Catalog available"
            }
        } else {
            sourceStatus = catalog?.isEmpty == false ? "Catalog loaded" : "Catalog unavailable"
        }
        return SettingsRow(
            label: profile.name,
            detail: syncResult?.message
                ?? (selected ? "Chat is using \(store.currentProfile?.defaultModel ?? profile.defaultModel)." : "Default model \(profile.defaultModel)"),
            status: StatusLine(
                dot: catalog?.isEmpty == false ? .ok : .attention,
                text: "\(sourceStatus) · \(syncResult?.modelCount ?? catalog?.count ?? 0) models"
            )
        ) {
            Menu {
                ForEach(models) { model in
                    Button {
                        store.switchChatModel(profileID: profile.id, model: model.id)
                    } label: {
                        HStack {
                            Text(model.displayName)
                            if store.defaultProfileID == profile.id && store.currentProfile?.defaultModel == model.id {
                                Image(systemName: "checkmark")
                            }
                        }
                    }
                }
            } label: {
                Text(selected ? "\(store.currentProfile?.defaultModel ?? "Selected")" : "Choose model…")
                    .lineLimit(1)
            }
            .menuStyle(.button)
            .buttonStyle(.settings(.soft))
            .disabled(store.settingsBusy || store.profilesLoading)
            .help("Choose a model from this profile for chat.")

            Button {
                Task {
                    syncingProfiles.insert(profile.id)
                    defer { syncingProfiles.remove(profile.id) }
                    syncResults[profile.id] = await store.syncOpenRouterCatalog(id: profile.id)
                }
            } label: {
                if syncingProfiles.contains(profile.id) {
                    ProgressView().controlSize(.small)
                } else {
                    Image(systemName: "arrow.clockwise")
                }
            }
            .buttonStyle(.settings(.soft))
            .disabled(store.settingsBusy || store.profilesLoading)
            .help("Sync the OpenRouter model catalog. This does not verify the API key.")
            .accessibilityLabel("Sync OpenRouter model catalog")

            Button("Remove", systemImage: "trash") {
                profileToRemove = profile
            }
            .buttonStyle(.settings(.destructiveLink))
            .disabled(store.settingsBusy)
        }
    }
}

private struct OpenRouterProfileSheet: View {
    @Bindable var store: AppStore
    @Environment(\.dismiss) private var dismiss
    @State private var name = "OpenRouter"
    @State private var apiKey = ""
    @State private var defaultModel = "openrouter/auto"
    @State private var baseURL = ""

    private var canCreate: Bool {
        !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !apiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !defaultModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !store.settingsBusy
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Add OpenRouter profile")
                .font(.system(size: Theme.headline, weight: .semibold))
            Meta(text: "Your API key stays in local credentials. The model defaults to openrouter/auto; the catalog can be selected after the profile is added.")

            TextField("Profile name", text: $name)
                .textFieldStyle(.field)
            SecureField("OpenRouter API key", text: $apiKey)
                .textFieldStyle(.field)
            TextField("Default model", text: $defaultModel)
                .textFieldStyle(.field)
            TextField("Base URL (optional)", text: $baseURL, prompt: Text("https://openrouter.ai/api/v1"))
                .textFieldStyle(.field)
            Text("Leave the base URL empty to use OpenRouter’s default endpoint.")
                .font(.system(size: Theme.micro))
                .foregroundStyle(Theme.textSubtle)

            if let error = store.settingsError {
                Text(error)
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }

            HStack {
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(store.settingsBusy)
                Spacer()
                Button(store.settingsBusy ? "Adding…" : "Add profile") {
                    Task {
                        let created = await store.createOpenRouterProfile(
                            name: name.trimmingCharacters(in: .whitespacesAndNewlines),
                            apiKey: apiKey.trimmingCharacters(in: .whitespacesAndNewlines),
                            defaultModel: defaultModel.trimmingCharacters(in: .whitespacesAndNewlines),
                            baseURL: baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
                        )
                        if created { dismiss() }
                    }
                }
                .buttonStyle(.primary)
                .keyboardShortcut(.defaultAction)
                .disabled(!canCreate)
            }
            .padding(.top, 6)
        }
        .padding(24)
        .frame(width: 440)
        .task { store.dismissSettingsError() }
    }
}
