use rushdino_workspace_hack as _;

include!(concat!(env!("OUT_DIR"), "/chat_prompts.rs"));

pub mod guide;
pub mod plugins;
pub mod skills;
pub mod tools;
