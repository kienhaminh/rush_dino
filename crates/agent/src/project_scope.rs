use std::future::Future;

/// Which Project the running turn works for. Work outside any scope (inbox,
/// cron) sees no Library and only global Knowledge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectScope {
    Main,
    Project(String),
}

impl ProjectScope {
    pub fn project_id(&self) -> Option<&str> {
        match self {
            Self::Main => None,
            Self::Project(id) => Some(id),
        }
    }
}

tokio::task_local! {
    static SCOPE: ProjectScope;
}

pub async fn within<F: Future>(scope: Option<ProjectScope>, future: F) -> F::Output {
    match scope {
        Some(scope) => SCOPE.scope(scope, future).await,
        None => future.await,
    }
}

pub fn current() -> Option<ProjectScope> {
    SCOPE.try_with(Clone::clone).ok()
}

/// The scope of a user conversation: its bound Project, or Main.
pub fn of_conversation(project_id: Option<String>) -> ProjectScope {
    project_id.map_or(ProjectScope::Main, ProjectScope::Project)
}
