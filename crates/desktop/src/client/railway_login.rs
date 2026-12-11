//! Native Railway OAuth login. Only the public client ID is cached locally.

use std::{fs, io::Write, time::Duration};

use super::loopback_redirect::LoopbackRedirect;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const REDIRECT: &str = "http://127.0.0.1:38657/callback";
const SCOPES: &str = "openid project:viewer";
const TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
struct Registration {
    client_id: String,
}
#[derive(Deserialize)]
struct Token {
    access_token: String,
}

/// Opens Railway in the user's browser and returns a short-lived access token.
/// Dropping this future cancels the login and closes its loopback listener.
pub async fn login() -> Result<String, String> {
    tokio::time::timeout(TIMEOUT, login_inner())
        .await
        .map_err(|_| "Railway sign-in timed out. Please try again.".to_string())?
}

async fn login_inner() -> Result<String, String> {
    // Binding first also serializes registration and prevents parallel login attempts.
    let listener = LoopbackRedirect::bind_port(38657).await
        .map_err(|_| "Could not start Railway sign-in: local port 38657 is in use. Close the other application or sign-in and try again.".to_string())?;
    let http = reqwest::Client::builder()
        .user_agent(concat!("RushDino/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "Could not initialize Railway sign-in.".to_string())?;
    let client_id = client_id(&http).await?;
    let verifier = random_string();
    let state = random_string();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = reqwest::Url::parse("https://backboard.railway.com/oauth/auth")
        .map_err(|_| "Invalid Railway authorization URL.".to_string())?;
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", client_id.as_str()),
        ("redirect_uri", REDIRECT),
        ("scope", SCOPES),
        ("state", state.as_str()),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("prompt", "consent"),
    ]);
    open::that(url.as_str())
        .map_err(|_| "Could not open the browser for Railway sign-in.".to_string())?;
    let (_keep_open, cancel) = tokio::sync::oneshot::channel();
    let callback = listener
        .wait(cancel, TIMEOUT)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Railway sign-in cancelled.".to_owned())?;
    let code = parse_callback(&callback, &state)?;
    let response = http
        .post("https://backboard.railway.com/oauth/token")
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id.as_str()),
            ("code", code.as_str()),
            ("redirect_uri", REDIRECT),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await
        .map_err(|_| "Could not reach Railway to complete sign-in.".to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "Railway could not complete sign-in (HTTP {}).",
            response.status().as_u16()
        ));
    }
    let token: Token = response
        .json()
        .await
        .map_err(|_| "Railway returned an invalid sign-in response.".to_string())?;
    if token.access_token.is_empty() {
        return Err("Railway returned an empty access token.".to_string());
    }
    Ok(token.access_token)
}

fn random_string() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

async fn client_id(http: &reqwest::Client) -> Result<String, String> {
    let path = super::profiles::servers_file_path().with_file_name("railway-discovery-client.json");
    match fs::read(&path) {
        Ok(bytes) => {
            let saved: Registration = serde_json::from_slice(&bytes)
                .map_err(|_| "The saved Railway sign-in configuration is invalid.".to_string())?;
            if saved.client_id.is_empty() {
                return Err("The saved Railway sign-in configuration is invalid.".to_string());
            }
            return Ok(saved.client_id);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Could not read the Railway sign-in configuration.".to_string()),
    }
    let response = http.post("https://backboard.railway.com/oauth/register")
        .json(&serde_json::json!({"client_name":"RushDino", "scope":SCOPES, "redirect_uris":[REDIRECT], "token_endpoint_auth_method":"none", "grant_types":["authorization_code"], "response_types":["code"]}))
        .send().await.map_err(|_| "Could not reach Railway to register sign-in.".to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "Railway could not register sign-in (HTTP {}).",
            response.status().as_u16()
        ));
    }
    let registration: Registration = response
        .json()
        .await
        .map_err(|_| "Railway returned an invalid registration response.".to_string())?;
    if registration.client_id.is_empty() {
        return Err("Railway returned an invalid registration response.".to_string());
    }
    let parent = path
        .parent()
        .ok_or("Could not locate Railway sign-in configuration.")?;
    fs::create_dir_all(parent)
        .map_err(|_| "Could not create Railway sign-in configuration directory.".to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| "Could not save Railway sign-in configuration.".to_string())?;
    let data = serde_json::json!({"client_id": registration.client_id}).to_string();
    file.write_all(data.as_bytes())
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| "Could not save Railway sign-in configuration.".to_string())?;
    file.persist(&path)
        .map_err(|_| "Could not save Railway sign-in configuration.".to_string())?;
    Ok(registration.client_id)
}

fn parse_callback(callback: &str, expected_state: &str) -> Result<String, String> {
    let url = reqwest::Url::parse(callback).map_err(|_| "Invalid Railway callback.".to_owned())?;
    let mut state = None;
    let mut code = None;
    let mut error = None;
    for (key, value) in url.query_pairs() {
        let slot = match key.as_ref() {
            "state" => &mut state,
            "code" => &mut code,
            "error" => &mut error,
            _ => continue,
        };
        if slot.replace(value.into_owned()).is_some() {
            return Err("Invalid Railway sign-in response.".to_string());
        }
    }
    if state.as_deref() != Some(expected_state) {
        return Err("Railway sign-in state did not match. Please try again.".to_string());
    }
    if error.is_some() {
        return Err("Railway sign-in was denied or cancelled.".to_string());
    }
    code.filter(|code| !code.is_empty())
        .ok_or_else(|| "Railway did not provide an authorization code.".to_string())
}

#[cfg(test)]
mod tests {
    use super::parse_callback;

    #[test]
    fn validates_state_and_handles_denial_and_duplicate_parameters() {
        assert_eq!(
            parse_callback(
                "http://127.0.0.1:38657/callback?code=abc%2Bdef&state=expected",
                "expected"
            )
            .unwrap(),
            "abc+def"
        );
        assert!(
            parse_callback(
                "http://127.0.0.1:38657/callback?code=abc&state=wrong",
                "expected"
            )
            .is_err()
        );
        assert!(
            parse_callback(
                "http://127.0.0.1:38657/callback?error=access_denied&state=expected",
                "expected"
            )
            .is_err()
        );
        assert!(
            parse_callback(
                "http://127.0.0.1:38657/callback?code=abc&state=expected&state=wrong",
                "expected"
            )
            .is_err()
        );
        assert!(
            parse_callback("http://127.0.0.1:38657/callback?state=expected", "expected").is_err()
        );
    }
}
