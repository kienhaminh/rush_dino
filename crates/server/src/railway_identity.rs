//! Railway OAuth verification. Access tokens are used only during verification.

use std::{collections::HashMap, sync::OnceLock, time::Duration};

use serde_json::{json, Value};
use tokio::sync::Mutex;

const BASE: &str = "https://backboard.railway.com";
static CLIENTS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("RushDino Railway pairing")
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "Could not initialize Railway connection".into())
}

async fn response_json(request: reqwest::RequestBuilder) -> Result<Value, String> {
    let response = request.send().await.map_err(|_| "Railway request failed")?;
    if !response.status().is_success() {
        return Err("Railway rejected the request".into());
    }
    response
        .json()
        .await
        .map_err(|_| "Invalid Railway response".into())
}

pub(crate) async fn authorize_url(
    callback: &str,
    state: &str,
    challenge: &str,
) -> Result<(String, String), String> {
    let callback_url = reqwest::Url::parse(callback).map_err(|_| "Invalid OAuth callback")?;
    if callback_url.scheme() != "https"
        || callback_url.host_str().is_none()
        || callback_url.fragment().is_some()
    {
        return Err("Railway callback must be an HTTPS URL".into());
    }
    let client = http_client()?;
    // Serialize registration so concurrent pairing attempts reuse the same client.
    let mut clients = CLIENTS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .await;
    let client_id = if let Some(id) = clients.get(callback) {
        id.clone()
    } else {
        let registration =
            response_json(client.post(format!("{BASE}/oauth/register")).json(&json!({
                "client_name": "RushDino",
                "redirect_uris": [callback],
                "token_endpoint_auth_method": "none",
                "grant_types": ["authorization_code"],
                "response_types": ["code"],
                "scope": "openid project:member"
            })))
            .await?;
        let id = registration
            .get("client_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or("Invalid Railway client registration")?
            .to_owned();
        clients.insert(callback.to_owned(), id.clone());
        id
    };
    drop(clients);
    let mut url = reqwest::Url::parse(&format!("{BASE}/oauth/auth"))
        .map_err(|_| "Invalid Railway authorization URL")?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", callback)
        .append_pair("scope", "openid project:member")
        .append_pair("state", state)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("prompt", "consent");
    Ok((url.into(), client_id))
}

pub(crate) async fn verify(
    callback: &str,
    client_id: &str,
    code: &str,
    verifier: &str,
    project_id: &str,
    environment_id: &str,
    service_id: &str,
) -> Result<(), String> {
    let client = http_client()?;
    let token = response_json(client.post(format!("{BASE}/oauth/token")).form(&[
        ("grant_type", "authorization_code"),
        ("client_id", client_id),
        ("redirect_uri", callback),
        ("code", code),
        ("code_verifier", verifier),
    ]))
    .await?;
    let access_token = token
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("Railway did not issue an access token")?;
    // An omitted scope means it is identical to the requested scope (RFC 6749).
    if !scope_allows(&token) {
        return Err("Railway did not grant project member access".into());
    }
    let identity = response_json(
        client
            .get(format!("{BASE}/oauth/me"))
            .bearer_auth(access_token),
    )
    .await?;
    let user_id = identity
        .get("sub")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("Railway did not identify the signed-in user")?;
    let mut result = response_json(client.post(format!("{BASE}/graphql/v2")).bearer_auth(access_token).json(&json!({
        "query": "query PairingAccess($project: String!, $environment: String!, $service: String!) { project(id: $project) { id viewerRole workspace { id } services { edges { node { id } } } } externalWorkspaces { id projects { id } } environment(id: $environment) { id projectId canAccess } serviceInstance(serviceId: $service, environmentId: $environment) { id environmentId serviceId } }",
        "variables": { "project": project_id, "environment": environment_id, "service": service_id }
    }))).await?;
    if result
        .get("errors")
        .and_then(Value::as_array)
        .is_some_and(|errors| !errors.is_empty())
    {
        return Err("Railway could not confirm access to this service".into());
    }
    if result["data"]["project"]
        .get("viewerRole")
        .is_some_and(Value::is_null)
    {
        let membership = response_json(client.post(format!("{BASE}/graphql/v2")).bearer_auth(access_token).json(&json!({
            "query": "query WorkspaceMembers($project: String!) { project(id: $project) { id workspace { id members { id role } } } }",
            "variables": { "project": project_id }
        }))).await?;
        if membership
            .get("errors")
            .and_then(Value::as_array)
            .is_some_and(|errors| !errors.is_empty())
            || membership["data"]["project"]["id"].as_str() != Some(project_id)
            || membership["data"]["project"]["workspace"]["id"]
                != result["data"]["project"]["workspace"]["id"]
        {
            return Err("Railway could not confirm workspace membership".into());
        }
        result["data"]["project"]["workspace"]["members"] =
            membership["data"]["project"]["workspace"]["members"].clone();
    }
    if !grant_allows(
        &result["data"],
        user_id,
        project_id,
        environment_id,
        service_id,
    ) {
        return Err("Railway account lacks access to this service".into());
    }
    Ok(())
}

fn scope_allows(token: &Value) -> bool {
    match token.get("scope") {
        None => true,
        Some(scope) => scope
            .as_str()
            .is_some_and(|scope| scope.split_whitespace().any(|s| s == "project:member")),
    }
}

// Keep the grant check together: neither project visibility nor workspace role alone
// proves that this particular OAuth grant includes the requested project.
fn grant_allows(
    data: &Value,
    user_id: &str,
    project_id: &str,
    environment_id: &str,
    service_id: &str,
) -> bool {
    let project = &data["project"];
    let workspace = &project["workspace"];
    let workspace_id = workspace["id"].as_str().filter(|id| !id.is_empty());
    let selected = workspace_id.is_some_and(|workspace_id| {
        data["externalWorkspaces"]
            .as_array()
            .is_some_and(|workspaces| {
                workspaces.iter().any(|selected| {
                    selected["id"].as_str() == Some(workspace_id)
                        && selected["projects"].as_array().is_some_and(|projects| {
                            projects
                                .iter()
                                .any(|project| project["id"].as_str() == Some(project_id))
                        })
                })
            })
    });
    let role_allowed = match &project["viewerRole"] {
        Value::String(role) => matches!(role.as_str(), "ADMIN" | "MEMBER" | "EDITOR"),
        Value::Null if project.get("viewerRole").is_some() => {
            workspace["members"].as_array().is_some_and(|members| {
                members.iter().any(|member| {
                    member["id"].as_str() == Some(user_id)
                        && matches!(member["role"].as_str(), Some("ADMIN" | "MEMBER"))
                })
            })
        }
        _ => false,
    };
    project["id"].as_str() == Some(project_id)
        && selected
        && role_allowed
        && data["environment"]["id"].as_str() == Some(environment_id)
        && data["environment"]["projectId"].as_str() == Some(project_id)
        && data["environment"]["canAccess"].as_bool() == Some(true)
        && project["services"]["edges"]
            .as_array()
            .is_some_and(|edges| {
                edges
                    .iter()
                    .any(|edge| edge["node"]["id"].as_str() == Some(service_id))
            })
        && data["serviceInstance"]["environmentId"].as_str() == Some(environment_id)
        && data["serviceInstance"]["serviceId"].as_str() == Some(service_id)
        && data["serviceInstance"]["id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn granted_data() -> Value {
        json!({
            "project": {"id":"p", "viewerRole":null, "services":{"edges":[{"node":{"id":"s"}}]}, "workspace":{"id":"w", "members":[{"id":"u", "role":"ADMIN"}]}},
            "externalWorkspaces":[{"id":"w", "projects":[{"id":"p"}]}],
            "environment":{"id":"e", "projectId":"p", "canAccess":true},
            "service":{"id":"s", "projectId":"p"},
            "serviceInstance":{"id":"i", "serviceId":"s", "environmentId":"e"}
        })
    }

    #[test]
    fn workspace_admin_can_pair_only_with_the_selected_project_and_service() {
        let mut data = granted_data();
        assert!(grant_allows(&data, "u", "p", "e", "s"));
        data["externalWorkspaces"][0]["projects"] = json!([]);
        assert!(!grant_allows(&data, "u", "p", "e", "s"));
        data = granted_data();
        data["environment"]["canAccess"] = json!(false);
        assert!(!grant_allows(&data, "u", "p", "e", "s"));
        data = granted_data();
        assert!(!grant_allows(&data, "u", "p", "other", "s"));
        assert!(!grant_allows(&data, "u", "p", "e", "other"));
        assert!(!grant_allows(&data, "other", "p", "e", "s"));
    }

    #[test]
    fn rejects_explicitly_reduced_oauth_scope() {
        assert!(scope_allows(&json!({})));
        assert!(scope_allows(&json!({"scope":"openid project:member"})));
        assert!(!scope_allows(&json!({"scope":"openid project:viewer"})));
        assert!(!scope_allows(&json!({"scope":null})));
    }

    #[test]
    fn explicit_viewer_is_denied_even_when_workspace_role_is_admin() {
        let mut data = granted_data();
        data["project"]["viewerRole"] = json!("VIEWER");
        assert!(!grant_allows(&data, "u", "p", "e", "s"));
    }
}
