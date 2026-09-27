//! Task grants and task credentials. A grant is a closed capability set that
//! delegation can only narrow; a credential is an opaque bearer token whose
//! SHA-256 digest is the only persisted form.
use std::collections::BTreeSet;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::RngCore;
use sha2::{Digest, Sha256};

pub const TASK_TOKEN_PREFIX: &str = "rdtask_";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    capabilities: BTreeSet<String>,
}

impl Grant {
    pub fn new<I, S>(capabilities: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            capabilities: capabilities.into_iter().map(Into::into).collect(),
        }
    }

    pub fn holds(&self, capability: &str) -> bool {
        self.capabilities.contains(capability)
    }

    /// The child's authority: never more than either side.
    pub fn intersect(&self, other: &Grant) -> Grant {
        Grant {
            capabilities: self
                .capabilities
                .intersection(&other.capabilities)
                .cloned()
                .collect(),
        }
    }

    pub fn capabilities(&self) -> impl Iterator<Item = &str> {
        self.capabilities.iter().map(String::as_str)
    }
}

pub struct TaskCredential {
    pub token: String,
    pub digest: String,
}

pub fn issue_task_credential() -> TaskCredential {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let token = format!("{TASK_TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes));
    let digest = token_digest(&token);
    TaskCredential { token, digest }
}

pub fn token_digest(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}
