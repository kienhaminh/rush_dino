//! File products expose only their own actions, creation kinds and fields.
//! The typed boundary converts directly to the shared device job executor.
use super::file_ops::{Action, FileOps, FileOptions};
use crate::linked_files::reaches_spaces;
use crate::spaces::{
    browse::Kind,
    local_jobs::{CellEdit, TextEdit},
    SpaceStore,
};
use async_trait::async_trait;
use rushdino_agent::{
    runtime_context::RunTrigger, ToolCategory, ToolContext, ToolMetadata, TypedTool,
};
use rushdino_common::Result;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

macro_rules! file_tool {
    (
        $tool:ident, $spec:ident, $plugin:literal, $args:ident, $action:ident, $kind:ident,
        [$($extra:ident),*], [$($template:ident),*], { $($field:ident: $ty:ty),* }
    ) => {
        #[derive(Deserialize, JsonSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $action {
            List,
            Search,
            ReadFile,
            CreateFile,
            WriteFile,
            EditFile,
            CopyFile,
            MoveFile,
            DeleteFile,
            LocalJobStatus,
            CancelLocalJob,
            $($extra,)*
        }
        impl From<$action> for Action {
            fn from(value: $action) -> Self {
                match value {
                    $action::List => Self::List,
                    $action::Search => Self::Search,
                    $action::ReadFile => Self::ReadFile,
                    $action::CreateFile => Self::CreateFile,
                    $action::WriteFile => Self::WriteFile,
                    $action::EditFile => Self::EditFile,
                    $action::CopyFile => Self::CopyFile,
                    $action::MoveFile => Self::MoveFile,
                    $action::DeleteFile => Self::DeleteFile,
                    $action::LocalJobStatus => Self::LocalJobStatus,
                    $action::CancelLocalJob => Self::CancelLocalJob,
                    $($action::$extra => Self::$extra,)*
                }
            }
        }
        #[derive(Deserialize, JsonSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $kind {
            $($template,)*
        }
        #[derive(Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $args {
            pub action: $action,
            pub path: Option<String>,
            pub query: Option<String>,
            pub cursor: Option<String>,
            pub content: Option<String>,
            pub edits: Option<Vec<TextEdit>>,
            pub to: Option<String>,
            pub offset: Option<u64>,
            #[schemars(range(min = 1))]
            pub limit: Option<u64>,
            pub expected_modified_at: Option<String>,
            pub parent: Option<String>,
            pub name: Option<String>,
            pub kind: Option<$kind>,
            pub operation_id: Option<String>,
            pub wait_ms: Option<u64>,
            $(pub $field: Option<$ty>,)*
        }
        pub struct $tool {
            store: SpaceStore,
        }
        impl $tool {
            pub(crate) fn new(store: SpaceStore) -> Self {
                Self { store }
            }
            fn parse(args: &Value) -> Option<Action> {
                serde_json::from_value::<$action>(args.get("action")?.clone())
                    .ok()
                    .map(Into::into)
            }
        }
        #[async_trait]
        impl TypedTool for $tool {
            type Args = $args;
            type Output = Value;
            const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
                &rushdino_agent::tool_catalog::$spec;
            fn metadata(&self) -> ToolMetadata {
                ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Registered)
            }
            fn offered(&self, ctx: &ToolContext) -> bool {
                reaches_spaces(ctx) && ($plugin == "space" || ctx.trigger != RunTrigger::TaskCoordinator)
            }
            fn concurrency_safe_for_args(&self, args: &Value) -> bool {
                Self::parse(args).is_some_and(|a| a.is_read_only())
            }
            fn allows_read_only(&self, args: &Value) -> bool {
                Self::parse(args).is_some_and(|a| a.is_read_only())
            }
            fn blocks_provisional_routine(&self, args: &Value) -> bool {
                Self::parse(args).is_none_or(|a| a.blocks_provisional_routine())
            }
            fn is_status_poll(&self, args: &Value) -> bool {
                Self::parse(args).is_some_and(|a| a.is_status_poll())
            }
            async fn call(&self, ctx: &ToolContext, args: $args) -> Result<Value> {
                let options = FileOptions {
                    path: args.path,
                    query: args.query,
                    cursor: args.cursor,
                    content: args.content,
                    edits: args.edits,
                    to: args.to,
                    offset: args.offset,
                    limit: args.limit,
                    expected_modified_at: args.expected_modified_at,
                    parent: args.parent,
                    name: args.name,
                    kind: args.kind.map(|kind| match kind {
                        $($kind::$template => Kind::$template,)*
                    }),
                    operation_id: args.operation_id,
                    wait_ms: args.wait_ms,
                    $($field: args.$field,)*
                    ..Default::default()
                };
                FileOps {
                    store: &self.store,
                    plugin: $plugin,
                }
                .execute(ctx, args.action.into(), options)
                .await
            }
        }
    };
}

file_tool!(
    SpaceTool, SPACE, "space", SpaceArgs, SpaceAction, SpaceKind,
    [ListSpaces, DefaultSpace, EnqueueLocalCheck, CreateArtifact, CreateFolder, ViewPage],
    [File, Doc, Folder, Text, Image, Audio, Footage, Other],
    {
        space_id: String, file_id: String, region_id: String, region_hash: String,
        base_revision: String, width: u32, height: u32, top: u32
    }
);
file_tool!(
    DocumentsTool, DOCUMENTS, "documents", DocumentsArgs, DocumentsAction, DocumentsKind,
    [CreateArtifact, CreateFolder, ViewPage], [File, Slides, SvgFrame],
    { cells: Vec<CellEdit>, page: u32, width: u32, height: u32, top: u32 }
);
file_tool!(
    CanvasTool, CANVAS, "design-studio", CanvasArgs, CanvasAction, CanvasKind,
    [CreateFolder, ViewPage], [File, Canvas, SvgFrame],
    { width: u32, height: u32, top: u32 }
);
file_tool!(
    MusicTool,
    MUSIC,
    "music",
    MusicArgs,
    MusicAction,
    MusicKind,
    [],
    [Song],
    {}
);

#[cfg(test)]
#[path = "spaces_tests.rs"]
mod tests;
