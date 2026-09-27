//! The per-task process Supervisor: a separate native helper that owns
//! confined execution domains. The server talks to it only through
//! [`protocol`]; a domain reaches its task only through [`channel`].
pub mod channel;
pub mod protocol;
