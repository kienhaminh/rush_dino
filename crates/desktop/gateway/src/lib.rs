//! Desktop local tool gateway runtime:
//! - `ConnectionManager`: maintains the bidirectional WSS/RPC link to the server
//! - `LocalToolExecutor`: executes invoked tools with `LocalToolRegistry`, `LocalPolicy`, and `TaskManager`
//! - `protocol` & `computer`: wire message types and `computer_use` action schema
//! - `tools`: pluggable local tools (`read`, `bash`, `edit`, `view_image`, `computer_use`)

pub mod computer;
pub mod connection;
pub mod executor;
pub mod policy;
pub mod protocol;
pub mod registry;
pub mod skills;
pub mod tasks;
pub mod tools;

pub use connection::ConnectionManager;
pub use executor::LocalToolExecutor;
pub use policy::LocalPolicy;
pub use protocol::{
    ClientHello, DeviceDescriptor, EncodedToolImage, PROTOCOL_VERSION, RemoteSkillSummary,
    RemoteToolSpec, RpcMessage, TOOL_IMAGE_FIELD, file_page,
};
pub use registry::{LocalTool, LocalToolContext, LocalToolRegistry};
pub use tasks::TaskManager;
