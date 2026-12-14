//! Local Client runtime for RushDino:
//! - `ConnectionManager`: maintains the bidirectional WSS/RPC link to the Cloud Server
//! - `LocalToolExecutor`: executes invoked tools with `LocalToolRegistry`, `LocalPolicy`, and `TaskManager`
//! - `tools`: pluggable local tools (`local_read`, `local_edit`, `local_write`, `local_glob`, `local_grep`, `local_bash`)

pub mod connection;
pub mod executor;
pub mod policy;
pub mod registry;
pub mod task_manager;
pub mod tools;

pub use connection::ConnectionManager;
pub use executor::LocalToolExecutor;
pub use policy::LocalPolicy;
pub use registry::{LocalTool, LocalToolContext, LocalToolRegistry};
pub use task_manager::TaskManager;
