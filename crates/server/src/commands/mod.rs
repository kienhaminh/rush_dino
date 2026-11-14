//! Command admission shared by the HTTP routes, the CLI and the agent tool.
mod caller;
mod catalog_commands;
pub(crate) mod http;
mod machine;
mod management;
mod pipeline;
mod redaction;
mod registry;
mod service;
mod system_commands;

pub use caller::Caller;
use pipeline::unsupported_version;
use registry::parse_arguments;
pub use registry::{Availability, CommandHandler, Invocation, Registry};
pub use service::{CommandService, RuntimeFacts};
