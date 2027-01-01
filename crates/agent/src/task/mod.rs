//! Shared task queue: types, atomic SQLite store, and lightweight peer matcher.
pub mod matcher;
pub mod store;
pub mod types;

pub use matcher::match_peer;
pub use store::TaskStore;
pub use types::{NewTask, Task, TaskPriority, TaskQuery, TaskStatus, TaskUpdate};
