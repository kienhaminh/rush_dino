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
            Text("Sign in in your browser. RushDino will receive the local callback and connect automatically. Your OpenRouter API key is stored locally.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            if preparing {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Preparing sign-in…")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
            } else if failed {
                if let signInError {
                    Text(signInError)
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.danger)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } else if connection != nil {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(connection?.phase == .connecting ? "Connecting…" : "Waiting for browser sign-in…")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
                if session != nil, connection?.phase == .waiting {
                    Button("Open sign-in page again") { openBrowser() }
                        .buttonStyle(.settings(.soft))
                }
            }

            HStack {
                Button("Cancel") {
                    stopAttempt()
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)
                Spacer()
                if failed {
                    Button("Try again") { retry() }
                        .buttonStyle(.primary)
                        .keyboardShortcut(.defaultAction)
                }
            }
            .padding(.top, 6)
        }
        .padding(24)
        .frame(width: 460)
        .task {
            loginTask = Task { await startLogin() }
            await loginTask?.value
        }
        .onChange(of: connection?.phase) { _, phase in
            if phase == .connected {
                session = nil
                NSApp.activate()
                dismiss()
            } else if phase == .failed {
                signInError = connection?.error ?? store.settingsError ?? "OpenRouter sign-in failed. Try again."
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
            fail("Could not start the local sign-in listener. Try again.", attempt: currentAttempt)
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
                fail(store.settingsError ?? "Could not connect to OpenRouter. Try again.", attempt: currentAttempt)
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
                fail("The browser could not open. Try again.", attempt: currentAttempt)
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
                    ?? "Could not start the local sign-in listener. Try again.",
                attempt: currentAttempt
            )
        }
    }

    private func openBrowser() {
        guard let session else { return }
        guard NSWorkspace.shared.open(session.authURL) else {
            fail("The browser could not open. Try again.", attempt: attempt)
            return
        }
    }

    private func retry() {
        stopAttempt()
        active = true
        loginTask = Task { await startLogin() }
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
