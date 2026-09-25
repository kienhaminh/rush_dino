import RushDinoCore
import SwiftUI

/// Which profile the editor sheet is open for.
struct ProfileEditorTarget: Identifiable {
    /// nil when creating a new profile.
    let profileID: String?
    let draft: ProfileDraft
    var id: String { profileID ?? "new" }
}

/// Create or edit a model profile. The provider is fixed once created, and a
/// blank key field keeps the stored key.
struct ProfileEditorSheet: View {
    @Bindable var store: AppStore
    let target: ProfileEditorTarget
    @Environment(\.dismiss) private var dismiss
    @State private var draft = ProfileDraft()
    @State private var apiKey = ""
    @State private var models: [String] = []

    private var isNew: Bool { target.profileID == nil }

    private var canSave: Bool {
        !draft.name.trimmingCharacters(in: .whitespaces).isEmpty
            && !draft.defaultModel.trimmingCharacters(in: .whitespaces).isEmpty
            && !(isNew && draft.providerKind.requiresAPIKey && apiKey.isEmpty)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(isNew ? "Add model profile" : "Edit model profile")
                .font(.system(size: Theme.body, weight: .semibold))
            Form {
                TextField("Name", text: $draft.name)
                Picker("Provider", selection: $draft.providerKind) {
                    ForEach(ProviderKind.allCases) { Text($0.title).tag($0) }
                }
                .disabled(!isNew)
                if models.isEmpty {
                    TextField("Model", text: $draft.defaultModel, prompt: Text("e.g. claude-sonnet-5"))
                } else {
                    Picker("Model", selection: $draft.defaultModel) {
                        ForEach(modelChoices, id: \.self) { Text($0).tag($0) }
                    }
                }
                TextField("Base URL", text: $draft.baseURL, prompt: Text("Default endpoint"))
                if draft.usesOAuth {
                    LabeledContent("Sign-in", value: "OAuth")
                } else {
                    SecureField(
                        "API key",
                        text: $apiKey,
                        prompt: Text(isNew ? (draft.providerKind.requiresAPIKey ? "Required" : "Optional") : "Unchanged")
                    )
                }
            }
            .formStyle(.grouped)
            if let error = store.settingsError {
                Text(error).font(.system(size: Theme.micro)).foregroundStyle(Theme.brick)
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(isNew ? "Add" : "Save") { save() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!canSave || store.settingsBusy)
            }
        }
        .padding(20)
        .frame(width: 440)
        .task {
            draft = target.draft
            store.dismissSettingsError()
            if let id = target.profileID {
                models = await store.profileModels(id: id)
            }
        }
    }

    /// Catalog models plus the current value, so an off-catalog model stays selectable.
    private var modelChoices: [String] {
        models.contains(draft.defaultModel) || draft.defaultModel.isEmpty ? models : [draft.defaultModel] + models
    }

    private func save() {
        var draft = draft
        draft.apiKey = apiKey.isEmpty ? nil : apiKey
        Task {
            if await store.saveProfile(id: target.profileID, draft) { dismiss() }
        }
    }
}

/// Enter a new value for one credential. The current value is never shown.
struct SecretEntrySheet: View {
    @Bindable var store: AppStore
    let key: CredentialKey
    let context: String
    @Environment(\.dismiss) private var dismiss
    @State private var value = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 4) {
                Text(key.title).font(.system(size: Theme.body, weight: .semibold))
                Meta(text: context)
            }
            SecureField("Paste the new value", text: $value)
                .textFieldStyle(.roundedBorder)
            if let error = store.settingsError {
                Text(error).font(.system(size: Theme.micro)).foregroundStyle(Theme.brick)
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Save") {
                    Task {
                        if await store.setCredential(key, value: value.trimmingCharacters(in: .whitespacesAndNewlines)) {
                            dismiss()
                        }
                    }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.settingsBusy)
            }
        }
        .padding(20)
        .frame(width: 400)
        .task { store.dismissSettingsError() }
    }
}
