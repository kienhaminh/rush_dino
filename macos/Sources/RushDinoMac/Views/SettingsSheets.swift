import RushDinoCore
import SwiftUI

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
                .textFieldStyle(.field)
            if let error = store.settingsError {
                Text(error).font(.system(size: Theme.micro)).foregroundStyle(Theme.danger)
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
                .buttonStyle(.primary)
                .keyboardShortcut(.defaultAction)
                .disabled(value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.settingsBusy)
            }
        }
        .padding(20)
        .frame(width: 400)
        .task { store.dismissSettingsError() }
    }
}
