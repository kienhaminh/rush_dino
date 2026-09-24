import Foundation

/// Spawns and supervises the bundled `rushdino-server` helper process.
public final class BackendProcess: @unchecked Sendable {
    private let process: Process
    public let baseURL: String
    public let secretHex: String

    private init(process: Process, baseURL: String, secretHex: String) {
        self.process = process
        self.baseURL = baseURL
        self.secretHex = secretHex
    }

    /// Start the server binary on a free local port and wait until healthy.
    public static func start() async throws -> BackendProcess {
        let port = try freePort()
        let baseURL = "http://127.0.0.1:\(port)"
        let secretHex = Signer.randomSecretHex()

        let process = Process()
        process.executableURL = try serverBinaryURL()
        process.currentDirectoryURL = FileManager.default.homeDirectoryForCurrentUser
        // `Process.environment` replaces the whole environment: start from ours
        // so PATH, HOME, and RUSHDINO_HOME carry through.
        var environment = ProcessInfo.processInfo.environment
        environment["RUSHDINO_HOST"] = "127.0.0.1"
        environment["RUSHDINO_PORT"] = String(port)
        environment["RUSHDINO_SECURITY__DASHBOARD_AUTH_ENABLED"] = "false"
        environment["RUSHDINO_SECURITY__HMAC_AUTH_ENABLED"] = "true"
        environment["RUSH_DINO_API_SECRET"] = secretHex
        environment["RUSH_DINO_TRANSIENT_CONFIG"] = "1"
        environment["RUSHDINO_BACKGROUND"] = "1"
        environment["RUST_LOG"] = environment["RUST_LOG"] ?? "info"
        process.environment = environment
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()

        let backend = BackendProcess(process: process, baseURL: baseURL, secretHex: secretHex)
        for _ in 0..<80 {
            if await isHealthy(baseURL) { return backend }
            if !process.isRunning {
                throw APIError(message: "rushdino-server exited early with status \(process.terminationStatus)")
            }
            try await Task.sleep(for: .milliseconds(125))
        }
        backend.stop()
        throw APIError(message: "rushdino-server did not become healthy in time")
    }

    public func stop() {
        guard process.isRunning else { return }
        process.terminate()
    }

    private static func isHealthy(_ baseURL: String) async -> Bool {
        guard let url = URL(string: baseURL + "/healthz") else { return false }
        let request = URLRequest(url: url, timeoutInterval: 0.5)
        guard let (_, response) = try? await URLSession.shared.data(for: request) else { return false }
        return (response as? HTTPURLResponse)?.statusCode == 200
    }

    /// Locate `rushdino-server`: env override, app bundle Resources, or next to this binary.
    static func serverBinaryURL() throws -> URL {
        let fm = FileManager.default
        if let override = ProcessInfo.processInfo.environment["RUSHDINO_SERVER_BIN"] {
            return URL(fileURLWithPath: override)
        }
        var candidates: [URL] = []
        if let resources = Bundle.main.resourceURL {
            candidates.append(resources.appendingPathComponent("rushdino-server"))
        }
        if let executable = Bundle.main.executableURL {
            candidates.append(executable.deletingLastPathComponent().appendingPathComponent("rushdino-server"))
        }
        if let found = candidates.first(where: { fm.isExecutableFile(atPath: $0.path) }) {
            return found
        }
        throw APIError(message: "rushdino-server binary not found (set RUSHDINO_SERVER_BIN)")
    }

    private static func freePort() throws -> UInt16 {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { throw APIError(message: "socket() failed") }
        defer { close(fd) }
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = 0
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        let bound = withUnsafeMutablePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockaddrPointer in
                bind(fd, sockaddrPointer, length) == 0
                    && getsockname(fd, sockaddrPointer, &length) == 0
            }
        }
        guard bound else { throw APIError(message: "could not reserve a local port") }
        return UInt16(bigEndian: address.sin_port)
    }
}
