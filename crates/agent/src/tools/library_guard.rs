use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use serde_json::Value;

use rushdino_common::{AppError, Result};

use crate::{
    library::Library,
    project_scope,
    tool_registry::Tool,
    tools::bash::{current_tool_execution_context, with_tool_execution_context},
};

/// A file tool that refuses paths reaching another Project's Library.
pub struct LibraryGuard {
    inner: Arc<dyn Tool>,
    description: String,
    library: Arc<Library>,
    home: PathBuf,
}

impl LibraryGuard {
    pub fn wrap(inner: impl Tool + 'static, library: Arc<Library>, home: PathBuf) -> Self {
        let description = if matches!(inner.name(), "write" | "edit") {
            format!(
                "{} In a Project run, absolute paths inside that Project's managed Library are \
                 also allowed. Approved Spec files and Library uploads are read-only.",
                inner.description()
            )
        } else {
            inner.description().to_owned()
        };
        Self {
            description,
            inner: Arc::new(inner),
            library,
            home,
        }
    }

    fn walks(&self) -> bool {
        matches!(self.inner.name(), "glob" | "grep")
    }

    fn target(&self, args: &Value) -> PathBuf {
        let base = if self.walks() || matches!(self.inner.name(), "write" | "edit") {
            current_tool_execution_context()
                .and_then(|ctx| ctx.workspace_override)
                .unwrap_or_else(|| self.home.clone())
        } else {
            self.home.clone()
        };
        match args.get("path").and_then(Value::as_str) {
            Some(path) if PathBuf::from(path).is_absolute() => PathBuf::from(path),
            Some(path) if self.inner.name() == "read" => {
                crate::tools::file_read::read_root(&self.home, path).join(path)
            }
            Some(path) => base.join(path),
            None => base,
        }
    }
}

#[async_trait]
impl Tool for LibraryGuard {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters(&self) -> Value {
        self.inner.parameters()
    }

    fn max_calls_per_turn(&self) -> Option<usize> {
        self.inner.max_calls_per_turn()
    }

    fn concurrency_safe(&self) -> bool {
        self.inner.concurrency_safe()
    }

    fn timeout(&self) -> Option<std::time::Duration> {
        self.inner.timeout()
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let writes = matches!(self.inner.name(), "write" | "edit");
        if writes && crate::specs::protected(&self.home, &self.target(&args)) {
            return Err(AppError::Validation(
                "approved Spec files are read-only; change a Spec with the spec tool's draft \
                 and submit actions"
                    .to_owned(),
            ));
        }
        if writes && crate::library::uploads::contains(&self.home, &self.target(&args)) {
            return Err(AppError::Validation(
                "Library uploads are read-only; write new Documents elsewhere in the managed folder"
                    .to_owned(),
            ));
        }
        if let Some(scope) = project_scope::current() {
            let target = self.target(&args);
            if let Some(owner) = self
                .library
                .foreign_owner(&scope, &target, self.walks())
                .await?
            {
                return Err(AppError::Validation(format!(
                    "{} reaches the Library of Project {owner}, which this Project cannot access; \
                     pass a path inside this Project",
                    target.display()
                )));
            }
            if writes {
                if let project_scope::ProjectScope::Project(project_id) = scope {
                    let managed = crate::library::canonical(&crate::library::managed_dir(
                        &self.home,
                        &project_id,
                    ));
                    let target = crate::library::canonical(&target);
                    if target.starts_with(&managed) {
                        if let Some(mut context) = current_tool_execution_context() {
                            let relative = target
                                .strip_prefix(&managed)
                                .ok()
                                .and_then(|path| path.to_str())
                                .map(|path| path.replace(std::path::MAIN_SEPARATOR, "/"));
                            let before = std::fs::read(&target).ok();
                            context.workspace_override = Some(managed);
                            let mut args = args;
                            args["path"] = Value::String(target.to_string_lossy().into_owned());
                            let written =
                                with_tool_execution_context(context, self.inner.execute(args))
                                    .await?;
                            if let (Some(relative), Ok(after)) = (relative, std::fs::read(&target))
                            {
                                if let Err(error) = self
                                    .library
                                    .record_agent_write(
                                        &project_id,
                                        &relative,
                                        before.as_deref(),
                                        &after,
                                    )
                                    .await
                                {
                                    tracing::warn!(%error, "Library agent write not recorded");
                                }
                            }
                            return Ok(written);
                        }
                    }
                }
            }
        }
        self.inner.execute(args).await
    }
}
