//! Caller tokens (ADR 0061): the server issues an unguessable token for each shell command or
//! background process it starts for an agent, maps it to that agent's [`Caller`], and revokes it
//! when the execution ends. A `rushdino` CLI call from that shell presents the token and the
//! server runs it as that Caller; nothing the shell reports about itself is trusted.
use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::caller::Caller;

/// The environment variable the agent's shell receives its token in.
pub const CALLER_TOKEN_ENV: &str = "RUSHDINO_CALLER_TOKEN";
/// The request header the CLI presents it in.
pub const CALLER_TOKEN_HEADER: &str = "x-rushdino-caller-token";
/// Every token starts with it, so redaction finds tokens it was not told about.
const PREFIX: &str = "rdct_";
/// Random bytes per token (256 bits).
const TOKEN_BYTES: usize = 32;
/// What output shows in a token's place.
pub const REDACTED: &str = "[REDACTED:caller_token]";
/// Added to an execution's own time limit, so a token outlives its execution only briefly if a
/// revocation is ever missed.
const GRACE: Duration = Duration::from_secs(60);

type Digest32 = [u8; 32];

struct Entry {
    caller: Caller,
    issued_at: Instant,
    expires_at: Instant,
}

/// Live mappings; only verified durable execution digests can be restored after restart.
#[derive(Default)]
pub struct CallerTokens {
    entries: Mutex<HashMap<Digest32, Entry>>,
}

pub struct RestoredExecutionLease {
    registry: Weak<CallerTokens>,
    digest: Digest32,
}

impl Drop for RestoredExecutionLease {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            registry.entries().remove(&self.digest);
        }
    }
}

impl CallerTokens {
    pub fn hold_restored(self: &Arc<Self>, bytes: &[u8]) -> Option<RestoredExecutionLease> {
        Some(RestoredExecutionLease {
            registry: Arc::downgrade(self),
            digest: bytes.try_into().ok()?,
        })
    }
    pub fn revoke_digest(&self, bytes: &[u8]) {
        if let Ok(digest) = <Digest32>::try_from(bytes) {
            self.entries().remove(&digest);
        }
    }
    /// Restore a capability bound to a still-owned durable execution.
    pub fn restore_digest(&self, bytes: &[u8], caller: Caller) -> rushdino_common::Result<()> {
        let digest: Digest32 = bytes.try_into().map_err(|_| {
            rushdino_common::AppError::Validation("invalid execution capability digest".into())
        })?;
        self.entries().insert(
            digest,
            Entry {
                caller,
                issued_at: Instant::now(),
                expires_at: Instant::now() + Duration::from_secs(365 * 24 * 3600),
            },
        );
        Ok(())
    }
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<Digest32, Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Issues a token for `caller`, valid until the returned handle drops or `limit` (plus a short
    /// grace) passes, whichever comes first.
    pub fn issue(self: &Arc<Self>, caller: Caller, limit: Duration) -> CallerToken {
        let bytes: [u8; TOKEN_BYTES] = rand::random();
        let mut secret = String::with_capacity(PREFIX.len() + TOKEN_BYTES * 2);
        secret.push_str(PREFIX);
        for byte in bytes {
            secret.push_str(&format!("{byte:02x}"));
        }
        let digest = digest(&secret);
        let expires_at = Instant::now() + limit.saturating_add(GRACE);
        let mut entries = self.entries();
        entries.retain(|_, entry| entry.expires_at > Instant::now());
        entries.insert(
            digest,
            Entry {
                caller,
                issued_at: Instant::now(),
                expires_at,
            },
        );
        CallerToken {
            registry: Arc::downgrade(self),
            digest,
            secret,
        }
    }

    /// The Caller a live token was issued for; none for an unknown, revoked or expired token.
    /// Tokens are looked up by their SHA-256 digest, so the secret is never compared byte by byte.
    pub fn resolve(&self, token: &str) -> Option<Caller> {
        let token = token.trim();
        if !token.starts_with(PREFIX) {
            return None;
        }
        let digest = digest(token);
        let mut entries = self.entries();
        match entries.get(&digest) {
            Some(entry) if entry.expires_at > Instant::now() => Some(entry.caller.clone()),
            Some(_) => {
                entries.remove(&digest);
                None
            }
            None => None,
        }
    }

    /// Revokes every token; returns how many there were.
    pub fn revoke_all(&self) -> usize {
        let mut entries = self.entries();
        let count = entries.len();
        entries.clear();
        count
    }

    /// Revokes the tokens of executions working for `conversation` (as their own conversation or
    /// as the root chat they work for), as resetting it does.
    pub fn revoke_conversation(&self, conversation: &str) -> usize {
        let mut entries = self.entries();
        let before = entries.len();
        entries.retain(|_, entry| {
            entry.caller.conversation.as_deref() != Some(conversation)
                && entry.caller.root_conversation.as_deref() != Some(conversation)
        });
        before - entries.len()
    }

    /// How many tokens are live.
    pub fn len(&self) -> usize {
        let now = Instant::now();
        self.entries()
            .values()
            .filter(|entry| entry.expires_at > now)
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Revokes every token each time `engaged` turns true (the kill switch).
    pub fn watch_kill_switch(self: &Arc<Self>, mut engaged: watch::Receiver<Option<Instant>>) {
        let registry = Arc::downgrade(self);
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        handle.spawn(async move {
            loop {
                let cutoff = *engaged.borrow_and_update();
                if let Some(cutoff) = cutoff {
                    let Some(registry) = registry.upgrade() else {
                        return;
                    };
                    let mut entries = registry.entries();
                    let before = entries.len();
                    entries.retain(|_, entry| entry.issued_at > cutoff);
                    let revoked = before - entries.len();
                    if revoked > 0 {
                        tracing::info!(revoked, "kill switch revoked caller tokens");
                    }
                }
                if engaged.changed().await.is_err() {
                    return;
                }
            }
        });
    }
}

fn digest(token: &str) -> Digest32 {
    Sha256::digest(token.as_bytes()).into()
}

/// A live token; dropping it revokes the token.
pub struct CallerToken {
    registry: Weak<CallerTokens>,
    digest: Digest32,
    secret: String,
}

impl CallerToken {
    /// The secret the execution's environment carries.
    pub fn secret(&self) -> &str {
        &self.secret
    }

    /// `text` with this token, and anything else shaped like a caller token, replaced.
    pub fn redact(&self, text: &str) -> String {
        redact(&text.replace(&self.secret, REDACTED))
    }
}

impl Drop for CallerToken {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            registry.entries().remove(&self.digest);
        }
    }
}

impl fmt::Debug for CallerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CallerToken([redacted])")
    }
}

/// `text` with every substring shaped like a caller token replaced by [`REDACTED`].
pub fn redact(text: &str) -> String {
    if !text.contains(PREFIX) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(PREFIX) {
        out.push_str(&rest[..at]);
        let after = &rest[at + PREFIX.len()..];
        let hex = after
            .bytes()
            .take_while(|b| b.is_ascii_hexdigit())
            .count()
            .min(TOKEN_BYTES * 2);
        if hex == TOKEN_BYTES * 2 {
            out.push_str(REDACTED);
            rest = &after[hex..];
        } else {
            out.push_str(PREFIX);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "caller_tokens_tests.rs"]
mod tests;
