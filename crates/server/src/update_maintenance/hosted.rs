//! Operator-configured deploy targets. The desktop can only name the instance it saw.
use std::time::Duration;

use reqwest::{header::HeaderValue, Url};
use rushdino_common::{updates::HostedUpdate, AppError, Result};
use serde_json::{json, Value};

use super::{acquire_lease, maintenance, managed_service, release_lease, AppState};

pub(crate) struct HostedDeployment {
    id: String,
    target: Target,
}

enum Target {
    Webhook {
        url: Url,
        bearer: Option<HeaderValue>,
    },
    Railway {
        project_token: HeaderValue,
        service: String,
        environment: String,
    },
}

fn secret(value: &str) -> Option<HeaderValue> {
    let mut header = HeaderValue::from_str(value).ok()?;
    header.set_sensitive(true);
    Some(header)
}

impl HostedDeployment {
    pub(crate) fn configured() -> Option<Self> {
        if managed_service() {
            return None;
        }
        let env = |key: &str| std::env::var(key).ok().filter(|s| !s.trim().is_empty());
        let target = match (
            env("RUSHDINO_DEPLOY_WEBHOOK_URL"),
            env("RUSHDINO_DEPLOY_RAILWAY_TOKEN"),
        ) {
            (None, None) => return None,
            (Some(raw), None) => Target::webhook(&raw, env("RUSHDINO_DEPLOY_WEBHOOK_TOKEN")),
            (None, Some(token)) => Target::railway(
                &token,
                env("RAILWAY_SERVICE_ID"),
                env("RAILWAY_ENVIRONMENT_ID"),
            ),
            _ => None,
        };
        if target.is_none() {
            tracing::warn!("Hosted update configuration is invalid or ambiguous. Update requests are disabled.");
        }
        Some(Self {
            id: uuid::Uuid::new_v4().to_string(),
            target: target?,
        })
    }

    pub(super) fn status(&self, state: &AppState) -> HostedUpdate {
        HostedUpdate {
            deployment_id: self.id.clone(),
            pending: maintenance(state),
        }
    }
}

pub(crate) async fn deploy(state: &AppState, expected: &str) -> Result<()> {
    let host = state
        .hosted_update
        .as_ref()
        .ok_or_else(|| AppError::Conflict("This server has no deployment integration.".into()))?;
    if host.id != expected {
        return Err(AppError::Conflict(
            "The server changed. Refresh its status before updating.".into(),
        ));
    }
    let pending = || AppError::Conflict("A server update is already in progress.".into());
    let _guard = state.update_check_lock.try_lock().map_err(|_| pending())?;
    if maintenance(state) {
        return Err(pending());
    }
    // Cover the host response and Desktop's two-minute reconnect window.
    if !acquire_lease(state, Duration::from_secs(135)).await?.ready {
        return Err(AppError::Conflict(
            "The server is busy. Try again when active work has finished.".into(),
        ));
    }
    // Retain the bounded admission lease through handover. A rejected request
    // must not leave the workspace paused.
    if let Err(error) = host.target.trigger().await {
        release_lease(state).await?;
        return Err(error);
    }
    Ok(())
}

impl Target {
    fn webhook(raw: &str, token: Option<String>) -> Option<Self> {
        let url = Url::parse(raw).ok()?;
        let local = matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            || matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback());
        if !(url.scheme() == "https" || (local && url.scheme() == "http"))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        let bearer = match token {
            Some(value) => Some(secret(&format!("Bearer {value}"))?),
            None => None,
        };
        Some(Self::Webhook { url, bearer })
    }

    fn railway(token: &str, service: Option<String>, environment: Option<String>) -> Option<Self> {
        Some(Self::Railway {
            project_token: secret(token)?,
            service: service?,
            environment: environment?,
        })
    }

    async fn trigger(&self) -> Result<()> {
        let failed = || {
            AppError::Provider("The deployment host did not confirm the update. Check its activity before retrying.".into())
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| failed())?;
        let request = match self {
            Self::Webhook { url, bearer } => {
                let request = client.post(url.clone()).json(&json!({"action": "deploy"}));
                match bearer {
                    Some(token) => request.header(reqwest::header::AUTHORIZATION, token.clone()),
                    None => request,
                }
            }
            Self::Railway { project_token, service, environment } => client
                .post("https://backboard.railway.com/graphql/v2")
                .header("Project-Access-Token", project_token.clone())
                .json(&json!({
                    "query": "mutation Deploy($service: String!, $environment: String!) { serviceInstanceDeployV2(serviceId: $service, environmentId: $environment) }",
                    "variables": {"service":service,"environment":environment},
                })),
        };
        // Errors may contain a signed URL or private response body.
        let response = request.send().await.map_err(|_| failed())?;
        if !response.status().is_success() {
            return Err(failed());
        }
        if matches!(self, Self::Railway { .. }) {
            let reply = response.json::<Value>().await.map_err(|_| failed())?;
            if !railway_accepted(&reply) {
                return Err(failed());
            }
        }
        Ok(())
    }
}

fn railway_accepted(reply: &Value) -> bool {
    reply.get("errors").is_none()
        && reply["data"]["serviceInstanceDeployV2"]
            .as_str()
            .is_some_and(|id| !id.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_secrets_stay_on_trusted_transports() {
        for url in [
            "http://example.org",
            "file:///tmp/run",
            "https://user:pass@host",
            "http://127.0.0.1.example.com",
        ] {
            assert!(Target::webhook(url, None).is_none());
        }
        assert!(Target::webhook("https://example.org", Some("bad\nheader".into())).is_none());
        assert!(Target::railway("token", None, Some("production".into())).is_none());
    }

    #[test]
    fn graphql_http_success_alone_is_not_an_acknowledgement() {
        let mut reply = json!({"data":{"serviceInstanceDeployV2":"deployment-1"}});
        assert!(railway_accepted(&reply));
        reply["errors"] = json!([{"message":"failed"}]);
        assert!(!railway_accepted(&reply));
        assert!(!railway_accepted(&json!({"data":null})));
    }
}
