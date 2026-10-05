import AppKit
import RushDinoCore
import SwiftUI

struct OpenRouterSignInSheet: View {
    @Bindable var store: AppStore
    @Environment(\.dismiss) private var dismiss
    @State private var connection: ProviderOAuthConnection?
    @State private var session: OpenRouterOAuthSession?
    @State private var signInError: String?
    @State private var preparing = false
    @State private var failed = false
    @State private var active = true
    @State private var attempt = UUID()
    @State private var loginTask: Task<Void, Never>?

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Sign in to OpenRouter")
                .font(.system(size: Theme.headline, weight: .semibold))
            Text("Sign in in your browser. RushDino will receive the callback and connect automatically.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            if preparing {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Preparing sign-in…")
                        .font(.system(size: Theme.secondary))
                }
            } else if session != nil, !failed {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(connection?.phase == .connecting ? "Connecting…" : "Waiting for browser sign-in…")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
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
                        stopAttempt()
                    } else {
                        dismiss()
                    }
                }
                .keyboardShortcut(.cancelAction)
                Spacer()
            }
        }
        .padding(24)
        .frame(width: 460)
        .onChange(of: connection?.phase) { _, phase in
            if phase == .connected {
                session = nil
                NSApp.activate()
                dismiss()
            } else if phase == .failed {
                signInError = connection?.error ?? store.settingsError ?? "OpenRouter sign-in failed. Cancel and try again."
                failed = true
                cancelServerSession()
            }
        }
        .onDisappear {
            active = false
            stopAttempt()
        }
    }

    private func startLogin() async {
        let currentAttempt = UUID()
        attempt = currentAttempt
        signInError = nil
        preparing = true
        failed = false
        connection?.cancel()
        connection = nil
        cancelServerSession()

        defer {
            if attempt == currentAttempt { preparing = false }
        }

        let state = UUID().uuidString
        guard let requestedCallback = URL(string: "http://localhost:0/openrouter/callback") else {
            fail("Could not start the local sign-in listener. Cancel and try again.", attempt: currentAttempt)
            return
        }

        let pending = ProviderOAuthConnection(redirectURL: requestedCallback, state: state)
        connection = pending
        do {
            try await pending.start()
            guard isCurrent(currentAttempt) else {
                pending.cancel()
                return
            }

            let started = await store.beginOpenRouterOAuth(
                callbackURL: pending.callbackURL,
                state: state
            )
            guard let started else {
                guard isCurrent(currentAttempt) else {
                    pending.cancel()
                    return
                }
                pending.cancel()
                fail(store.settingsError ?? "Could not connect to OpenRouter. Cancel and try again.", attempt: currentAttempt)
                return
            }

            guard isCurrent(currentAttempt) else {
                pending.cancel()
                await store.cancelOpenRouterOAuth(sessionID: started.sessionID)
                return
            }

            session = started
            pending.receive { callback in
                guard self.isCurrent(currentAttempt) else { return false }
                NSApp.activate()
                return await store.finishOpenRouterOAuth(started, redirectURL: callback)
            }
            if !NSWorkspace.shared.open(started.authURL) {
                pending.cancel()
                fail("The browser could not open. Cancel and try again.", attempt: currentAttempt)
            }
        } catch is CancellationError {
            pending.cancel()
        } catch {
            guard isCurrent(currentAttempt) else {
                pending.cancel()
                return
            }
            pending.cancel()
            fail(
                (error as? LocalizedError)?.errorDescription
                    ?? "Could not start the local sign-in listener. Cancel and try again.",
                attempt: currentAttempt
            )
        }
    }

    private func stopAttempt() {
        attempt = UUID()
        loginTask?.cancel()
        loginTask = nil
        connection?.cancel()
        connection = nil
        preparing = false
        failed = false
        signInError = nil
        cancelServerSession()
    }

    private func cancelServerSession() {
        guard let session else { return }
        self.session = nil
        Task { await store.cancelOpenRouterOAuth(sessionID: session.sessionID) }
    }

    private func fail(_ message: String, attempt currentAttempt: UUID) {
        guard isCurrent(currentAttempt) else { return }
        signInError = message
        failed = true
        connection?.cancel()
        connection = nil
        cancelServerSession()
    }

    private func isCurrent(_ currentAttempt: UUID) -> Bool {
        active && attempt == currentAttempt && !Task.isCancelled
    }
}
