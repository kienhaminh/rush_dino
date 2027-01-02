//! RushDino agent core: prompt assembly, provider adapter, tool registry, built-in tools,
//! and standard ReAct loop.

pub mod bootstrap;
pub mod constants;
pub mod dreaming;
pub mod guard;
pub mod helpers;
pub mod memory;
pub mod plugin;
pub mod prompt;
pub mod provider;
pub mod react_loop;
pub mod routine;
pub mod sandbox;
pub mod session;
pub mod steering;
pub mod task;
pub mod team;
pub mod tool_registry;
pub mod tools;
pub mod trace;
