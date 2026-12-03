//! Command admission shared by the HTTP routes, the CLI and the agent tool.
mod catalog_commands;
pub(crate) mod http;
mod management;
mod pipeline;
mod redaction;
mod registry;
mod service;
mod system_commands;

use pipeline::unsupported_version;
use registry::parse_arguments;
pub(crate) use registry::{Availability, CommandHandler, Invocation, Registry};
pub(crate) use service::{CommandService, RuntimeFacts};
