pub mod linux;
pub mod macos;
pub mod manager;

pub use manager::{ServiceManager, detect};
