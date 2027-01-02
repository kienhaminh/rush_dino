//! Basic built-in toolset registration helper for [`ToolRegistry`].
use std::{path::PathBuf, sync::Arc, time::Duration};

use super::{
    BashTool, MemoryTool, PluginTool, ReadFileTool, RoutineTool, SkillsTool, StatusCallback,
    StatusTool, TaskTool, TeamTool, WebFetchTool, WriteFileTool,
};
use crate::{
    memory::MemoryStore, routine::RoutineStore, sandbox::TurnSandbox, session::SessionStore,
    tool_registry::ToolRegistry,
};

/// Configuration for registering the basic built-in toolset.
#[derive(Clone)]
pub struct BasicToolsConfig {
    pub work_dir: PathBuf,
    pub bash_timeout: Option<Duration>,
    pub web_fetch_timeout: Option<Duration>,
    pub on_status: Option<StatusCallback>,
    pub sandbox: Option<TurnSandbox>,
    pub memory: Option<(MemoryStore, String)>,
    pub memory_session: Option<(String, SessionStore)>,
    pub team: Option<TeamTool>,
    pub task: Option<TaskTool>,
    pub skills: Option<SkillsTool>,
    pub plugin: Option<PluginTool>,
    pub routine: Option<(RoutineStore, String)>,
}

impl BasicToolsConfig {
    pub fn new(work_dir: impl Into<PathBuf>) -> Self {
        Self {
            work_dir: work_dir.into(),
            bash_timeout: None,
            web_fetch_timeout: None,
            on_status: None,
            sandbox: None,
            memory: None,
            memory_session: None,
            team: None,
            task: None,
            skills: None,
            plugin: None,
            routine: None,
        }
    }

    pub fn with_bash_timeout(mut self, timeout: Duration) -> Self {
        self.bash_timeout = Some(timeout);
        self
    }

    pub fn with_web_fetch_timeout(mut self, timeout: Duration) -> Self {
        self.web_fetch_timeout = Some(timeout);
        self
    }

    pub fn with_status_callback(mut self, callback: StatusCallback) -> Self {
        self.on_status = Some(callback);
        self
    }

    pub fn with_sandbox(mut self, sandbox: TurnSandbox) -> Self {
        self.sandbox = Some(sandbox);
        self
    }

    pub fn with_memory(mut self, store: MemoryStore, author: impl Into<String>) -> Self {
        self.memory = Some((store, author.into()));
        self
    }

    pub fn with_memory_session(
        mut self,
        session_id: impl Into<String>,
        sessions: SessionStore,
    ) -> Self {
        self.memory_session = Some((session_id.into(), sessions));
        self
    }

    pub fn with_team(mut self, team: TeamTool) -> Self {
        self.team = Some(team);
        self
    }

    pub fn with_task(mut self, task: TaskTool) -> Self {
        self.task = Some(task);
        self
    }

    pub fn with_skills(mut self, skills: SkillsTool) -> Self {
        self.skills = Some(skills);
        self
    }

    pub fn with_plugin(mut self, plugin: PluginTool) -> Self {
        self.plugin = Some(plugin);
        self
    }

    pub fn with_routine(mut self, store: RoutineStore, bot_id: impl Into<String>) -> Self {
        self.routine = Some((store, bot_id.into()));
        self
    }
}

/// Registers the basic built-in tools (`read_file`, `write_file`, `bash`, `web_fetch`,
/// `update_status`, and `memory` when configured) into `registry`.
pub fn register_basic_tools(registry: &mut ToolRegistry, config: BasicToolsConfig) {
    let mut read_file = ReadFileTool::new(&config.work_dir);
    let mut write_file = WriteFileTool::new(&config.work_dir);
    let mut bash = BashTool::new(&config.work_dir);
    if let Some(timeout) = config.bash_timeout {
        bash = bash.with_timeout(timeout);
    }
    let mut web_fetch = WebFetchTool::new();
    if let Some(timeout) = config.web_fetch_timeout {
        web_fetch = web_fetch.with_timeout(timeout);
    }
    if let Some(sandbox) = config.sandbox {
        read_file = read_file.with_sandbox(sandbox.clone());
        write_file = write_file.with_sandbox(sandbox.clone());
        bash = bash.with_sandbox(sandbox.clone());
        web_fetch = web_fetch.with_sandbox(sandbox);
    }

    registry
        .register(Arc::new(read_file))
        .register(Arc::new(write_file))
        .register(Arc::new(bash))
        .register(Arc::new(web_fetch))
        .register(Arc::new(StatusTool::new(config.on_status)));

    if let Some((store, author)) = config.memory {
        let mut tool = MemoryTool::new(store, author);
        if let Some((session_id, sessions)) = config.memory_session {
            tool = tool.with_session(session_id, sessions);
        }
        registry.register(Arc::new(tool));
    }

    if let Some(team) = config.team {
        registry.register(Arc::new(team));
    }

    if let Some(task) = config.task {
        registry.register(Arc::new(task));
    }

    if let Some(skills) = config.skills {
        registry.register(Arc::new(skills));
    }

    if let Some(plugin) = config.plugin {
        registry.register(Arc::new(plugin));
    }

    if let Some((store, bot_id)) = config.routine {
        registry.register(Arc::new(RoutineTool::new(store, bot_id)));
    }
}

/// Creates a new [`ToolRegistry`] preloaded with the 5 basic built-in tools.
pub fn basic_registry(config: BasicToolsConfig) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    register_basic_tools(&mut registry, config);
    registry
}
