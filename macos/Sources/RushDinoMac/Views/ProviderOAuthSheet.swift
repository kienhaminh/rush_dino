import AppKit
import RushDinoCore
import SwiftUI

struct ProviderOAuthSheet: View {
    @Bindable var store: AppStore
    let kind: ProviderKind
    @Environment(\.dismiss) private var dismiss
    @State private var session: ProviderOAuthSession?
    @State private var redirect = ""
    @State private var signInError: String?
    @State private var preparing = false
    @State private var loginTask: Task<Void, Never>?
    @State private var failed = false
    @State private var active = true
    @State private var connection: ProviderOAuthConnection?
    @State private var attempt = UUID()

    private var title: String { kind == .openai ? "ChatGPT / Codex" : "Claude" }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Sign in to \(title)")
                .font(.system(size: Theme.headline, weight: .semibold))
            Text(kind == .openai
                 ? "Sign in in your browser. RushDino will receive the callback and connect automatically."
                 : "Sign in in your browser, then paste the authorization code shown there.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            if preparing {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Preparing sign-in…").font(.system(size: Theme.secondary))
                }
            } else if session != nil, !failed {
                if kind == .openai {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(connection?.phase == .connecting ? "Connecting…" : "Waiting for browser sign-in…")
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.textMuted)
                    }
                } else {
                    SecureField("Paste authorization code", text: $redirect)
                        .textFieldStyle(.field)
                        .disabled(store.settingsBusy)
                }
            } else if !failed {
                Button("Open sign-in page") {
                    loginTask = Task { await startLogin() }
                }
                .buttonStyle(.settings(.soft))
                .disabled(store.settingsBusy)
            }
            if let error = signInError ?? connection?.error {
                Text(error)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Button("Cancel") {
                    if preparing || session != nil || failed {
                        cancelLogin()
                    } else {
                        dismiss()
                    }
                }
                .keyboardShortcut(.cancelAction)
                Spacer()
                if kind == .anthropic, session != nil, !preparing, !failed {
                    Button(store.settingsBusy ? "Connecting…" : "Connect") {
                        loginTask = Task { await completeLogin() }
                    }
                    .buttonStyle(.primary)
                    .keyboardShortcut(.defaultAction)
                    .disabled(redirect.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.settingsBusy)
                }
            }
        }
        .padding(24)
        .frame(width: 460)
        .onChange(of: connection?.phase) { _, phase in
            if phase == .connected {
                NSApp.activate()
                dismiss()
            } else if phase == .failed {
                signInError = connection?.error ?? store.settingsError
                failed = true
            }
        }
        .onDisappear {
            active = false
            cancelLogin()
        }
    }

    private func startLogin() async {
        connection?.cancel()
        connection = nil
        let currentAttempt = UUID()
        attempt = currentAttempt
        signInError = nil
        preparing = true
        defer { if attempt == currentAttempt { preparing = false } }
        redirect = ""
        session = nil
        failed = false
        let started = await store.beginProviderOAuth(kind)
        guard active, attempt == currentAttempt, !Task.isCancelled else { return }
        session = started
        guard let started else {
            signInError = store.settingsError
            failed = true
            return
        }
        if kind == .openai {
            do {
                let pending = try ProviderOAuthConnection(session: started)
                connection = pending
                try await pending.start()
                guard active, attempt == currentAttempt, !Task.isCancelled else {
                    pending.cancel()
                    return
                }
                pending.receive { callback in
                    guard active, attempt == currentAttempt else { return false }
                    NSApp.activate()
                    return await store.finishProviderOAuth(started, redirect: callback)
                }
            } catch is CancellationError {
                return
            } catch {
                guard active, attempt == currentAttempt else { return }
                signInError = (error as? LocalizedError)?.errorDescription
                    ?? "Could not start the sign-in callback listener. Cancel and try again."
                failed = true
                return
            }
        }
        if !NSWorkspace.shared.open(started.authURL) {
            connection?.cancel()
            signInError = "The browser could not open. Cancel and try again."
            failed = true
        }
    }

    private func cancelLogin() {
        attempt = UUID()
        loginTask?.cancel()
        loginTask = nil
        connection?.cancel()
        connection = nil
        preparing = false
        session = nil
        redirect = ""
        signInError = nil
        failed = false
    }

    private func completeLogin() async {
        guard let session else { return }
        signInError = nil
        let currentAttempt = attempt
        let connected = await store.finishProviderOAuth(session, redirect: redirect)
        guard active, attempt == currentAttempt, !Task.isCancelled else { return }
        if connected {
            dismiss()
        } else {
            signInError = store.settingsError
            failed = true
            redirect = ""
        }
    }
}
