//! Exchanges approval in the local browser for a code minted by the selected RushDino server.
use std::time::Duration;

use reqwest::{Client, Url};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;

use super::{loopback_redirect::LoopbackRedirect, railway_projects};

pub fn server_origin(address: &str) -> Result<String, String> {
    let input = address.trim().trim_end_matches('/');
    let host = input.strip_prefix("https://").unwrap_or(input);
    railway_projects::railway_url(host)
        .ok_or_else(|| "Enter this service’s HTTPS domain ending in .up.railway.app, or clear the address to find it on Railway.".into())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Started {
    request_id: String,
    poll_secret: String,
    authorize_url: String,
}

#[derive(Deserialize)]
struct Approval {
    status: String,
    token: Option<String>,
}

async fn request<T: DeserializeOwned>(
    client: &Client,
    url: String,
    body: serde_json::Value,
) -> Result<T, String> {
    let response = client
        .post(url)
        .json(&body)
        .send()
        .await
        .map_err(|_| "Could not reach this Railway server.".to_owned())?;
    match response.status().as_u16() {
        200..=299 => response.json().await.map_err(|_| {
            "Unexpected pairing response. Update the RushDino server and try again.".into()
        }),
        404 | 405 | 401 => Err(
            "This server does not offer Railway sign-in. Update the RushDino server and try again."
                .into(),
        ),
        429 => Err("Too many pairing attempts. Please try again later.".into()),
        n => Err(format!(
            "The server declined the Railway pairing request (HTTP {n})."
        )),
    }
}

fn authorization_url(value: &str, origin: &str) -> Result<Url, String> {
    let invalid = || "This server returned an invalid Railway authorization URL.".to_owned();
    let url = Url::parse(value).map_err(|_| invalid())?;
    if url.origin().ascii_serialization() != "https://backboard.railway.com"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.path() != "/oauth/auth"
    {
        return Err(invalid());
    }
    let mut redirects = url.query_pairs().filter(|(key, _)| key == "redirect_uri");
    if redirects.next().map(|(_, value)| value.into_owned())
        != Some(format!("{origin}/api/railway/pair/callback"))
        || redirects.next().is_some()
    {
        return Err(invalid());
    }
    Ok(url)
}

fn browser_proof(callback: &str, request_id: &str) -> Result<String, String> {
    let url = Url::parse(callback).map_err(|_| "Invalid pairing callback.".to_owned())?;
    let mut states = url.query_pairs().filter(|(key, _)| key == "state");
    if !states.next().is_some_and(|(_, value)| value == request_id) || states.next().is_some() {
        return Err("The browser approval belongs to a different pairing request.".into());
    }
    if url.query_pairs().any(|(key, _)| key == "error") {
        return Err(
            "Railway authorization was denied. Choose an account with access to this service."
                .into(),
        );
    }
    let mut codes = url.query_pairs().filter(|(key, _)| key == "code");
    let proof = codes
        .next()
        .map(|(_, value)| value.into_owned())
        .filter(|v| !v.is_empty());
    proof
        .filter(|_| codes.next().is_none())
        .ok_or_else(|| "The browser did not return the device approval.".into())
}

pub async fn issue_code(address: &str) -> Result<String, String> {
    let origin = server_origin(address)?;
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(35))
        .build()
        .map_err(|_| "Could not initialize pairing.".to_owned())?;
    let listener = LoopbackRedirect::bind().await.map_err(|e| e.to_string())?;
    let port = Url::parse(&listener.redirect_uri())
        .ok()
        .and_then(|u| u.port())
        .ok_or("Missing loopback port.")?;
    let started: Started = request(
        &client,
        format!("{origin}/api/railway/pair/start"),
        json!({"callbackPort":port}),
    )
    .await?;
    let url = authorization_url(&started.authorize_url, &origin)?;
    open::that(url.as_str()).map_err(|_| "Could not open Railway in the browser.".to_owned())?;
    let (_sender, cancel) = tokio::sync::oneshot::channel();
    let callback = listener
        .wait(cancel, Duration::from_secs(300))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("Pairing cancelled.")?;
    let proof = browser_proof(&callback, &started.request_id)?;
    let approval: Approval = request(&client, format!("{origin}/api/railway/pair/poll"),
        json!({"requestId":started.request_id,"pollSecret":started.poll_secret,"browserProof":proof})).await?;
    if approval.status != "approved" {
        return Err("The approval expired or was denied. Start a new pairing request.".into());
    }
    approval
        .token
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "The server returned no connect code.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_issuer_callback_and_same_device_state() {
        let origin = server_origin("https://dino.up.railway.app/").unwrap();
        let auth = format!(
            "https://backboard.railway.com/oauth/auth?redirect_uri={origin}/api/railway/pair/callback"
        );
        assert!(authorization_url(&auth, &origin).is_ok());
        assert!(authorization_url(&auth.replace("dino.", "other."), &origin).is_err());
        assert!(
            authorization_url(
                &auth.replace("backboard.railway.com", "evil.example"),
                &origin
            )
            .is_err()
        );
        let approved = "http://127.0.0.1:4034/callback?state=local&code=proof";
        assert_eq!(browser_proof(approved, "local").unwrap(), "proof");
        assert!(browser_proof(approved, "other").is_err());
        assert!(browser_proof(&format!("{approved}&code=other"), "local").is_err());
    }
}
