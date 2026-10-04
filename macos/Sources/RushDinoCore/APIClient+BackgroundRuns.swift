import Foundation

extension APIClient {
    public func startBackgroundRun(_ request: BackgroundRunRequest) async throws -> BackgroundRun {
        var fields: [String: JSONValue] = ["message": .string(request.message)]
        if let title = request.title { fields["title"] = .string(title) }
        if let projectId = request.projectId { fields["projectId"] = .string(projectId) }
        if let kind = request.kind { fields["kind"] = .string(kind.rawValue) }
        let response = try await send("POST", "/api/background-runs", body: .object(fields))
        return try JSONDecoder().decode(BackgroundRun.self, from: JSONEncoder().encode(response))
    }

    public func getBackgroundRuns() async throws -> [BackgroundRun] {
        try await get("/api/background-runs", as: BackgroundRunListResponse.self).items
    }
}
