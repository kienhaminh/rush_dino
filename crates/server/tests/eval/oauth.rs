//! OAuth for eval shards. Only the source home's server refreshes tokens:
//! a refresh rotates the refresh token, so a shard that refreshed could sign
//! the source out. Shards hold the access token alone and take each new one
//! from the source between trials.

use std::{path::Path, time::Duration};

use rushdino_common::config::{AuthMethod, CredentialsConfig, ProfileSecrets};

/// What a shard holds for its chat profile: the API key, or the OAuth access
/// token and its expiry without the refresh token.
pub fn shard_secrets(source: Option<&ProfileSecrets>, auth: &AuthMethod) -> ProfileSecrets {
    let source = source.cloned().unwrap_or_default();
    match auth {
        AuthMethod::ApiKey => ProfileSecrets {
            api_key: source.api_key,
            ..ProfileSecrets::default()
        },
        AuthMethod::OAuth => ProfileSecrets {
            access_token: source.access_token,
            token_expires_at: source.token_expires_at,
            ..ProfileSecrets::default()
        },
        AuthMethod::None => ProfileSecrets::default(),
    }
}

/// The source home's current OAuth secrets for a shard, without the refresh
/// token. Fails when the source is signed out or its token expires within
/// `needed` of `now`, since a shard must never refresh it.
pub fn fresh_access_token(
    source: &Path,
    profile_id: &str,
    needed: Duration,
    now: i64,
) -> Result<ProfileSecrets, String> {
    let source = CredentialsConfig::load_from_path(source)
        .map_err(|err| format!("could not read the source credentials: {err}"))?;
    let secrets = shard_secrets(source.profiles.get(profile_id), &AuthMethod::OAuth);
    if secrets
        .access_token
        .as_deref()
        .is_none_or(|token| token.trim().is_empty())
    {
        return Err(format!(
            "profile {profile_id:?} is signed out; sign in through the source home"
        ));
    }
    let deadline = now + needed.as_secs() as i64;
    if let Some(expires_at) = secrets.token_expires_at.filter(|at| *at <= deadline) {
        return Err(format!(
            "the OAuth token of {profile_id:?} expires in {}s, before a trial can finish; \
             let the source home's server refresh it, then run again",
            expires_at - now
        ));
    }
    Ok(secrets)
}

#[cfg(test)]
#[path = "oauth_tests.rs"]
mod tests;
