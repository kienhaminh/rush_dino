import Foundation

/// Connection state returned by `GET /api/telegram/status`.
public struct TelegramStatus: Decodable, Sendable {
    public let enabled: Bool
    public let state: String
    public let botUsername: String?
    public let lastError: String?

    enum CodingKeys: String, CodingKey {
        case enabled, state
        case botUsername = "bot_username"
        case lastError = "last_error"
    }
}

/// A one-time account-pairing link returned by `POST /api/telegram/pairing`.
public struct TelegramPairingLink: Decodable, Sendable {
    public let code: String
    public let deepLink: String
    public let expiresAt: String
    public let botUsername: String

    enum CodingKeys: String, CodingKey {
        case code
        case deepLink = "deep_link"
        case expiresAt = "expires_at"
        case botUsername = "bot_username"
    }
}

public struct TelegramPairedUser: Decodable, Sendable, Identifiable {
    public let userID: Int64
    public let displayName: String
    public let username: String?

    public var id: Int64 { userID }

    enum CodingKeys: String, CodingKey {
        case userID = "user_id"
        case displayName = "display_name"
        case username
    }
}

/// Current pairing state. The server deliberately never returns an active code here.
public struct TelegramPairingStatus: Decodable, Sendable {
    public let state: String
    public let expiresAt: String?
    public let botUsername: String?
    public let pairedUsers: [TelegramPairedUser]

    enum CodingKeys: String, CodingKey {
        case state
        case expiresAt = "expires_at"
        case botUsername = "bot_username"
        case pairedUsers = "paired_users"
    }
}

extension APIClient {
    public func telegramStatus() async throws -> TelegramStatus {
        try await get("/api/telegram/status")
    }

    public func telegramPairingStatus() async throws -> TelegramPairingStatus {
        try await get("/api/telegram/pairing")
    }

    public func createTelegramPairing() async throws -> TelegramPairingLink {
        let response = try await send("POST", "/api/telegram/pairing")
        let data = try JSONEncoder().encode(response)
        return try JSONDecoder().decode(TelegramPairingLink.self, from: data)
    }

    public func cancelTelegramPairing() async throws {
        _ = try await send("DELETE", "/api/telegram/pairing")
    }

    public func unpairTelegramUser(_ userID: Int64) async throws {
        _ = try await send("DELETE", "/api/telegram/pairing/users/\(userID)")
    }

    public func updateTelegramConfiguration(
        enabled: Bool,
        allowedUserIDs: [Int64],
        allowedGroupIDs: [Int64] = [],
        groupResponseMode: String = "selective",
        groupCooldownSecs: Int = 60
    ) async throws {
        try await send("PATCH", "/api/config", body: .object([
            "telegram": .object([
                "enabled": .bool(enabled),
                "allowed_user_ids": .array(allowedUserIDs.map { .number(Double($0)) }),
                "allowed_group_ids": .array(allowedGroupIDs.map { .number(Double($0)) }),
                "group_response_mode": .string(groupResponseMode),
                "group_cooldown_secs": .number(Double(groupCooldownSecs)),
            ]),
        ]))
    }
}
