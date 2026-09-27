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

extension APIClient {
    public func telegramStatus() async throws -> TelegramStatus {
        try await get("/api/telegram/status")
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
