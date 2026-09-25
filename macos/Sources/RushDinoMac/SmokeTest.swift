import Foundation
import RushDinoCore

/// Headless `--smoke` check: boot the server, make a signed request, open
/// the chat socket, and exit 0 on success. Used by `scripts/build-and-run.sh smoke`.
enum SmokeTest {
    static func runAndExit() -> Never {
        let semaphore = DispatchSemaphore(value: 0)
        let status = LockedStatus()
        Task.detached {
            status.value = await run()
            semaphore.signal()
        }
        semaphore.wait()
        exit(status.value)
    }

    private static func run() async -> Int32 {
        var backend: BackendProcess?
        defer { backend?.stop() }
        do {
            backend = try await BackendProcess.start()
            guard let backend else { return 1 }
            print("smoke: server healthy at \(backend.baseURL)")
            let api = APIClient(baseURL: backend.baseURL, secretHex: backend.secretHex)
            // Auth must be enforced: an unsigned request is rejected...
            let unsigned = try await URLSession.shared.data(from: URL(string: backend.baseURL + "/api/profiles")!)
            let unsignedStatus = (unsigned.1 as? HTTPURLResponse)?.statusCode ?? 0
            guard unsignedStatus == 401 else {
                throw APIError(message: "expected 401 for unsigned request, got \(unsignedStatus)")
            }
            // ...and a signed one is accepted (this path needs no provider).
            _ = try await api.getJSON("/api/profiles")
            print("smoke: unsigned → 401, signed GET /api/profiles ok")
            let socket = try ChatSocket(api: api, conversationID: "desktop")
            try await socket.connect(conversationID: ConversationSelection.desktopDefaultID)
            try await socket.ping()
            print("smoke: chat socket ok")
            // Send a real chat frame; any server-authored reply (an `error`
            // frame without a provider) proves the payload shape is accepted.
            try await socket.sendChat("ping")
            let reply = try await firstEvent(socket.events, timeout: .seconds(10))
            socket.close()
            if case .failure(let message) = reply, message == "Chat connection closed" {
                throw APIError(message: "socket closed after chat send")
            }
            print("smoke: chat send answered with \(reply)")
            return 0
        } catch {
            print("smoke: FAILED: \(error.localizedDescription)")
            return 1
        }
    }
}

private func firstEvent(
    _ events: AsyncStream<ChatSocketEvent>,
    timeout: Duration
) async throws -> ChatSocketEvent {
    try await withThrowingTaskGroup(of: ChatSocketEvent?.self) { group in
        group.addTask {
            for await event in events { return event }
            return nil
        }
        group.addTask {
            try await Task.sleep(for: timeout)
            return nil
        }
        let first = try await group.next() ?? nil
        group.cancelAll()
        guard let first else { throw APIError(message: "no reply to chat send") }
        return first
    }
}

private final class LockedStatus: @unchecked Sendable {
    var value: Int32 = 1
}
