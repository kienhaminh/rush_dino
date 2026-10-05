import AppKit
import RushDinoCore
import SwiftUI

struct ProviderOAuthSheet: View {
    @Bindable var store: AppStore
    let kind: ProviderKind
    @Environment(\.dismiss) private var dismiss
    @State private var session: ProviderOAuthSession?
    @State private var redirect = ""
    @State private var browserError: String?
    @State private var needsRestart = false
    @State private var active = true
    @State private var connection: ProviderOAuthConnection?
    @State private var attempt = UUID()

    private var title: String { kind == .openai ? "ChatGPT / Codex" : "Claude" }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Sign in to \(title)")
                .font(.system(size: Theme.headline, weight: .semibold))
            if let session {
                Text(kind == .openai
                     ? "Sign in in your browser. RushDino will receive the callback and connect automatically."
                     : "Sign in in your browser, then paste the authorization code shown there.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Open sign-in page") { openBrowser(session) }
                    .buttonStyle(.settings(.soft))
                    .disabled(store.settingsBusy || needsRestart || kind == .openai && connection?.phase != .waiting)
                if kind == .openai, !needsRestart {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(connection?.phase == .connecting ? "Connecting…" : "Waiting for browser sign-in…")
                            .font(.system(size: Theme.secondary))
                            .foregroundStyle(Theme.textMuted)
                    }
                } else if kind == .anthropic {
                    SecureField("Paste authorization code", text: $redirect)
                        .textFieldStyle(.field)
                        .disabled(store.settingsBusy || needsRestart)
                }
            } else if store.settingsBusy {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Preparing sign-in…").font(.system(size: Theme.secondary))
                }
            }
            if let error = browserError ?? connection?.error ?? store.settingsError {
                Text(error)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Button("Cancel") {
                    active = false
                    attempt = UUID()
                    connection?.cancel()
                    dismiss()
                }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                if needsRestart || session == nil && !store.settingsBusy {
                    Button("Start again") { Task { await startLogin() } }
                        .buttonStyle(.primary)
                        .disabled(store.settingsBusy)
                } else if kind == .anthropic {
                    Button(store.settingsBusy ? "Connecting…" : "Connect") {
                        Task { await completeLogin() }
                    }
                    .buttonStyle(.primary)
                    .keyboardShortcut(.defaultAction)
                    .disabled(session == nil || redirect.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.settingsBusy)
                }
            }
        }
        .padding(24)
        .frame(width: 460)
        .task { await startLogin() }
        .onChange(of: connection?.phase) { _, phase in
            if phase == .connected {
                NSApp.activate()
                dismiss()
            } else if phase == .failed {
                needsRestart = true
            }
        }
        .onDisappear {
            active = false
            attempt = UUID()
            connection?.cancel()
        }
    }

    private func startLogin() async {
        connection?.cancel()
        connection = nil
        let currentAttempt = UUID()
        attempt = currentAttempt
        browserError = nil
        redirect = ""
        session = nil
        needsRestart = false
        let started = await store.beginProviderOAuth(kind)
        guard active, attempt == currentAttempt, !Task.isCancelled else { return }
        session = started
        guard let started else { return }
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
                browserError = (error as? LocalizedError)?.errorDescription
                    ?? "Could not start the sign-in callback listener. Start again."
                needsRestart = true
                return
            }
        }
        openBrowser(started)
    }

    private func openBrowser(_ session: ProviderOAuthSession) {
        browserError = NSWorkspace.shared.open(session.authURL) ? nil : "The browser could not open. Try opening the sign-in page again."
    }

    private func completeLogin() async {
        guard let session else { return }
        browserError = nil
        if await store.finishProviderOAuth(session, redirect: redirect) {
            dismiss()
        } else {
            needsRestart = true
            redirect = ""
        }
    }
}
