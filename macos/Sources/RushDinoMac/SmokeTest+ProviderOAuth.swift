import Foundation
import RushDinoCore

/// Failure modes covered: a provider can return an insecure or malformed authorization URL;
/// repeated starts can create duplicate profiles or lose config; chat can select an unconnected
/// profile; and the local server must reject a mismatched state before token exchange.
@MainActor
func oauthProviderRoundTrip(_ store: AppStore, api: APIClient) async throws -> JSONValue {
    let profilesBefore = try await api.getJSON("/api/profiles").arrayValue ?? []
    let existingIDs = Set(profilesBefore.compactMap { $0["id"]?.stringValue })

    func oauthProfiles(_ rows: [JSONValue], kind: ProviderKind) -> [JSONValue] {
        rows.filter {
            $0["provider_kind"]?.stringValue == kind.rawValue
                && $0["auth_method"]?.stringValue == "oauth"
        }
    }

    func oauthState(_ session: ProviderOAuthSession) throws -> (state: String, challenge: String) {
        guard let components = URLComponents(url: session.authURL, resolvingAgainstBaseURL: false),
              let state = components.queryItems?.first(where: { $0.name == "state" })?.value,
              !state.isEmpty,
              let challenge = components.queryItems?.first(where: { $0.name == "code_challenge" })?.value,
              !challenge.isEmpty,
              components.queryItems?.first(where: { $0.name == "code_challenge_method" })?.value == "S256" else {
            throw APIError(message: "provider OAuth: sign-in URL is missing PKCE or state")
        }
        let expectedHost = session.providerKind == .openai ? "auth.openai.com" : "claude.ai"
        guard components.scheme == "https", components.host == expectedHost,
              components.path == "/oauth/authorize" else {
            throw APIError(message: "provider OAuth: sign-in URL has the wrong provider or endpoint")
        }
        return (state, challenge)
    }

    func nonProfileConfig(_ value: JSONValue) -> JSONValue {
        guard case .object(var object) = value else { return value }
        object.removeValue(forKey: "profiles")
        return .object(object)
    }

    func cleanupCreatedProfiles() async throws {
        do {
            let rows = try await api.getJSON("/api/profiles").arrayValue ?? []
            let addedOAuthProfiles = rows.filter {
                guard let id = $0["id"]?.stringValue else { return false }
                return !existingIDs.contains(id)
                    && $0["auth_method"]?.stringValue == "oauth"
                    && [ProviderKind.openai.rawValue, ProviderKind.anthropic.rawValue]
                        .contains($0["provider_kind"]?.stringValue ?? "")
            }
            for profile in addedOAuthProfiles {
                if let id = profile["id"]?.stringValue { try await api.deleteProfile(id: id) }
            }
            let remainingRows = try await api.getJSON("/api/profiles").arrayValue ?? []
            guard !remainingRows.contains(where: {
                guard let id = $0["id"]?.stringValue else { return false }
                return !existingIDs.contains(id)
                    && $0["auth_method"]?.stringValue == "oauth"
                    && [ProviderKind.openai.rawValue, ProviderKind.anthropic.rawValue]
                        .contains($0["provider_kind"]?.stringValue ?? "")
            }) else {
                throw APIError(message: "provider OAuth: created profiles were not cleaned up")
            }
        } catch {
            await store.reloadSettings()
            throw error
        }
        await store.reloadSettings()
    }

    do {
        var providerEvidence: [String: JSONValue] = [:]
        for kind in [ProviderKind.openai, .anthropic] {
            await store.reloadSettings()
            let configBefore = try await api.getJSON("/api/config")
            let profileRowsBefore = try await api.getJSON("/api/profiles").arrayValue ?? []
            let oauthBefore = oauthProfiles(profileRowsBefore, kind: kind)
            let selectedBefore = store.chatModelChoice?.profileID

            guard let first = await store.beginProviderOAuth(kind) else {
                throw APIError(message: "provider OAuth: could not begin provider sign-in")
            }
            guard !store.settingsBusy else {
                throw APIError(message: "provider OAuth: begin left Settings busy")
            }
            let firstURL = try oauthState(first)
            let profilesAfterFirst = try await api.getJSON("/api/profiles").arrayValue ?? []
            let oauthAfterFirst = oauthProfiles(profilesAfterFirst, kind: kind)
            guard oauthAfterFirst.contains(where: { $0["id"]?.stringValue == first.profileID }),
                  oauthAfterFirst.count == (oauthBefore.isEmpty ? 1 : oauthBefore.count),
                  oauthBefore.isEmpty ? !existingIDs.contains(first.profileID) : oauthBefore.contains(where: { $0["id"]?.stringValue == first.profileID }) else {
                throw APIError(message: "provider OAuth: begin did not create or reuse one OAuth profile")
            }

            guard let second = await store.beginProviderOAuth(kind) else {
                throw APIError(message: "provider OAuth: repeated begin failed")
            }
            guard !store.settingsBusy, second.profileID == first.profileID,
                  second.sessionID != first.sessionID else {
                throw APIError(message: "provider OAuth: repeated begin changed profile or reused the session")
            }
            let secondURL = try oauthState(second)
            let profilesAfterSecond = try await api.getJSON("/api/profiles").arrayValue ?? []
            let oauthAfterSecond = oauthProfiles(profilesAfterSecond, kind: kind)
            guard profilesAfterSecond.compactMap({ $0["id"]?.stringValue }).count
                    == profilesAfterFirst.compactMap({ $0["id"]?.stringValue }).count,
                  oauthAfterSecond.count == oauthAfterFirst.count,
                  firstURL.state != secondURL.state,
                  firstURL.challenge != secondURL.challenge else {
                throw APIError(message: "provider OAuth: repeated begin duplicated a profile or reused PKCE state")
            }

            await store.reloadSettings()
            guard store.chatModelChoice?.profileID == selectedBefore,
                  store.chatModelChoice?.profileID != first.profileID,
                  store.chatModelChoice?.profileID != second.profileID,
                  nonProfileConfig(try await api.getJSON("/api/config")) == nonProfileConfig(configBefore) else {
                throw APIError(message: "provider OAuth: begin changed config or selected an unconnected profile")
            }

            let credentialsBefore = try await api.credentials()
            let oauthSecrets = credentialsBefore["profiles"]?[second.profileID]
            guard !["api_key", "access_token", "refresh_token"].contains(where: {
                oauthSecrets?[$0]?.stringValue == "***"
            }) else {
                throw APIError(message: "provider OAuth: the smoke profile unexpectedly has stored credentials")
            }
            let badRedirect: String
            if kind == .openai {
                let wrongState = "oauth-smoke-wrong-state-\(UUID().uuidString)"
                guard wrongState != secondURL.state else {
                    throw APIError(message: "provider OAuth: could not construct a distinct OpenAI state")
                }
                badRedirect = "http://localhost:1455/auth/callback?state=\(wrongState)"
            } else {
                guard secondURL.state != "wrong-state" else {
                    throw APIError(message: "provider OAuth: Anthropic state unexpectedly matched the smoke input")
                }
                badRedirect = "smoke#wrong-state"
            }

            let rejected = await store.finishProviderOAuth(second, redirect: badRedirect)
            guard !rejected, !store.settingsBusy,
                  let message = store.settingsError,
                  !message.isEmpty else {
                throw APIError(message: "provider OAuth: a mismatched state was not rejected with a visible idle error")
            }
            guard try await api.credentials() == credentialsBefore else {
                throw APIError(message: "provider OAuth: rejected state changed stored credentials")
            }

            do {
                _ = try await api.send(
                    "POST",
                    "/api/providers/\(APIClient.pathSegment(second.profileID))/connect-oauth/complete",
                    body: .object([
                        "session_id": .string(second.sessionID),
                        "redirect_url": .string(""),
                    ])
                )
                throw APIError(message: "provider OAuth: empty redirect unexpectedly completed")
            } catch let error as APIError where error.statusCode == 400 {
            } catch {
                throw APIError(message: "provider OAuth: rejected state did not consume the pending session")
            }

            guard let retry = await store.beginProviderOAuth(kind) else {
                throw APIError(message: "provider OAuth: retry could not start a fresh session")
            }
            let retryURL = try oauthState(retry)
            let profilesAfterRetry = try await api.getJSON("/api/profiles").arrayValue ?? []
            guard retry.profileID == first.profileID,
                  retry.sessionID != second.sessionID,
                  retryURL.state != secondURL.state,
                  retryURL.challenge != secondURL.challenge,
                  oauthProfiles(profilesAfterRetry, kind: kind).count == oauthAfterSecond.count,
                  store.chatModelChoice?.profileID == selectedBefore,
                  store.chatModelChoice?.profileID != retry.profileID,
                  nonProfileConfig(try await api.getJSON("/api/config")) == nonProfileConfig(configBefore),
                  try await api.credentials() == credentialsBefore,
                  !store.settingsBusy else {
                throw APIError(message: "provider OAuth: retry did not preserve profile, config, credentials, and chat selection")
            }

            providerEvidence[kind.rawValue] = .object([
                "profileReused": .bool(true),
                "noDuplicateProfile": .bool(true),
                "pkceAndStateValidated": .bool(true),
                "stateMismatchRejected": .bool(true),
                "rejectedSessionConsumed": .bool(true),
                "retryFresh": .bool(true),
                "configPreserved": .bool(true),
                "chatSelectionPreserved": .bool(true),
                "credentialsUnchanged": .bool(true),
            ])
        }

        try await cleanupCreatedProfiles()
        print("smoke: OpenAI and Anthropic OAuth profiles reused safely; PKCE, state rejection, and retry ok")
        return .object(providerEvidence)
    } catch {
        try? await cleanupCreatedProfiles()
        throw error
    }
}
