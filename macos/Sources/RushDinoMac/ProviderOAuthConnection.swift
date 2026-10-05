import Foundation
import Observation
import RushDinoCore

@MainActor
@Observable
final class ProviderOAuthConnection {
    enum Phase: Equatable { case preparing, waiting, connecting, connected, failed, cancelled }

    private(set) var phase = Phase.preparing
    private(set) var error: String?
    private let redirectURL: URL
    private let state: String
    private var receiver: ProviderOAuthCallback?
    private var receiveTask: Task<Void, Never>?

    var callbackURL: URL { receiver?.redirectURL ?? redirectURL }

    init(session: ProviderOAuthSession) throws {
        let items = URLComponents(url: session.authURL, resolvingAgainstBaseURL: false)?.queryItems ?? []
        let redirects = items.filter { $0.name == "redirect_uri" }
        let states = items.filter { $0.name == "state" }
        guard session.providerKind == .openai, redirects.count == 1, states.count == 1,
            let value = redirects.first?.value, value == "http://localhost:1455/auth/callback",
            let url = URL(string: value), let state = states.first?.value, !state.isEmpty
        else {
            throw APIError(message: "The provider returned an unsupported callback. Start sign-in again.")
        }
        redirectURL = url
        self.state = state
    }

    init(redirectURL: URL, state: String) {
        self.redirectURL = redirectURL
        self.state = state
    }

    func start() async throws {
        guard phase == .preparing else { throw CancellationError() }
        let started = try await ProviderOAuthCallback.start(redirectURL: redirectURL, state: state)
        guard phase == .preparing, !Task.isCancelled else {
            started.cancel()
            throw CancellationError()
        }
        receiver = started
        phase = .waiting
    }

    func receive(completion: @escaping @MainActor (String) async -> Bool) {
        guard phase == .waiting, receiveTask == nil, let receiver else { return }
        receiveTask = Task {
            do {
                let callback = try await receiver.waitForCallback()
                guard !Task.isCancelled, phase == .waiting else { return }
                phase = .connecting
                let connected = await completion(callback.absoluteString)
                guard !Task.isCancelled, phase == .connecting else { return }
                phase = connected ? .connected : .failed
            } catch is CancellationError {
                if phase != .cancelled { phase = .cancelled }
            } catch {
                guard !Task.isCancelled, phase != .cancelled else { return }
                self.error = (error as? LocalizedError)?.errorDescription
                    ?? "Could not receive the sign-in callback. Start again."
                phase = .failed
            }
        }
    }

    func cancel() {
        phase = .cancelled
        receiveTask?.cancel()
        receiveTask = nil
        receiver?.cancel()
        receiver = nil
    }
}
