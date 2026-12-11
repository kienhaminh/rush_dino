//! The `space` tool: bots find the operator's Spaces, list and read their files, write text files
//! (docs, songs, canvas frames), make folders and new files, and list what they made as a Result.
//! A turn fenced to one Space folder (a file's team chat) can write only in that Space.

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{snake_case_keys, ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::{AppError, Result};

use super::require_non_empty;
use crate::spaces::{kinds::NewFileKind, ResultRequest, SpaceStore};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpaceAction {
    /// Every Space: id, name, folder.
    ListSpaces,
    /// The Space's tree: folders and files with kinds (a `*.canvas` folder is one canvas).
    ListFiles,
    /// One file's text.
    ReadFile,
    /// The pages and frames of a `*.canvas`.
    ReadCanvas,
    /// Write a text file (created if missing). Replacing an existing file needs
    /// `expected_modified_at` from your last read, so a file someone changed since is not
    /// overwritten; a file over 1 MiB (a read returns only its start) is never rewritten.
    WriteFile,
    /// Make a folder.
    CreateFolder,
    /// Copy an existing generated artifact (including a binary) into the Space, keeping its filename.
    ImportArtifact,
    /// Make an empty named file or initialize a canvas, svg_frame, song or doc from its template.
    CreateFile,
    /// List a file of the Space (or a link) in its Results, so the operator finds what you made.
    SaveResult,
    /// The Space's Results, newest first.
    ListResults,
}

#[derive(Deserialize, JsonSchema)]
pub struct SpaceArgs {
    /// Operation to run
    pub action: SpaceAction,
    /// Destination Space. A Space file's team chat and its delegated turns default to their own Space.
    pub space_id: Option<String>,
    /// Path relative to the Space folder, `/`-separated (read_file, read_canvas, write_file,
    /// save_result). For import_artifact, the source file returned by a generator or produced in your workspace.
    pub path: Option<String>,
    /// Full new text of the file (write_file). A `*.song` file is JSON in format rushdino.song
    /// v1: title, language, key, meter, tempo, sections {name, startBar, bars}, notes {bar, beat, pitch, duration,
    /// syllable}, chords {bar, beat, symbol}, style, tracks {part, instrument, volume, mute,
    /// solo}. Bars and beats start at 1, duration is in beats, and pitch is a name like C4 or
    /// null for a rest. Instruments are General MIDI program numbers. Drum tracks can include
    /// steps {kick, snare, hat}, each with 16 booleans per bar. Read the song before editing,
    /// preserve other fields, and use the read revision. On conflict, reread and merge the edit.
    pub content: Option<String>,
    /// `modifiedAt` from your last read_file of this path; required to replace an existing file
    /// (write_file)
    pub expected_modified_at: Option<String>,
    /// Destination folder relative to the Space root (create_folder, create_file, import_artifact).
    pub parent: Option<String>,
    /// New folder or file name (create_folder, create_file); the kind's extension is added
    pub name: Option<String>,
    /// file (exact filename), canvas, svg_frame (inside a canvas or page), song or doc (create_file)
    pub kind: Option<NewFileKind>,
    /// Result title (save_result)
    pub title: Option<String>,
    /// One or two sentences on what the Result is (save_result)
    pub summary: Option<String>,
    /// An http(s) link, for a Result that is not a file (save_result)
    pub url: Option<String>,
    /// Stable unique ID for retrying the same publication.
    pub operation_id: Option<String>,
    /// Additional relative paths to publish together as one immutable project.
    pub manifest_paths: Option<Vec<String>>,
}

pub struct SpaceTool {
    store: SpaceStore,
}

impl SpaceTool {
    pub(crate) fn new(store: SpaceStore) -> Self {
        Self { store }
    }
}

#[async_trait]
impl TypedTool for SpaceTool {
    type Args = SpaceArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "space"
    }

    fn description(&self) -> &str {
        "Spaces are named places for the operator's files and bot deliverables. Kinds: canvas (a `*.canvas` folder of pages \
         (subfolders) holding .svg/.html frames). For a canvas, read_canvas then read the selected \
         frame; preserve unrelated markup and metadata when editing selected layers, and write the \
         complete frame with expected_modified_at from the read. On conflict, read again and merge. \
         Create a blank SVG frame with create_file kind svg_frame inside the canvas or a page. \
         Other kinds include song (`*.song`), doc (`*.md`), code, text, image, pdf, \
         audio. List Spaces, list and read \
         files, write text, make folders or files. Save reports, documents and other generated artifacts \
         as actual files in the Space for the task. In a Space file chat or its delegated work, omit \
         space_id to use that same Space. In other chats use the requested Space; import_artifact \
         copies an existing file from your workspace or generated documents into it. Call save_result \
         with the saved relative path and a stable unique operation_id so it shows in Results; \
         use manifest_paths for additional project files. Reuse that ID only to retry the same \
         publication; use a new ID for a new delivery. Delivered snapshot links are added to the reply. \
         A working file can be linked as [name](rushdino://space/<spaceId>/<url-encoded path>)."
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core("space", ToolCategory::Registered)
    }

    /// The operator's Spaces stay out of turns started by an outside channel's message.
    fn offered(&self, ctx: &ToolContext) -> bool {
        rushdino_agent::channel_turn::channel_of_context(ctx).is_none()
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        // Spaces, entries and Results are the HTTP records, serialized in camelCase.
        self.run(ctx, args).await.map(snake_case_keys)
    }
}

impl SpaceTool {
    async fn run(&self, ctx: &ToolContext, args: SpaceArgs) -> Result<Value> {
        if matches!(args.action, SpaceAction::ListSpaces) {
            return Ok(json!({ "items": self.store.spaces_for_turn(ctx).await? }));
        }
        let id = self.store.space_for_turn(ctx, args.space_id).await?;
        let bot = ctx.actor_or_main().to_owned();
        match args.action {
            SpaceAction::ListSpaces => unreachable!("handled above"),
            SpaceAction::ListFiles => self.store.tree(&id).await,
            SpaceAction::ReadFile => {
                let path = require_non_empty(args.path, "path")?;
                self.store.read(&id, &path).await
            }
            SpaceAction::ReadCanvas => {
                let path = require_non_empty(args.path, "path")?;
                self.store.canvas(&id, &path).await
            }
            SpaceAction::ListResults => Ok(json!({
                "items": self.store.results_for_turn(ctx, &id).await?
            })),
            SpaceAction::ImportArtifact => {
                self.store.check_turn_may_change(ctx, &id).await?;
                let source = require_non_empty(args.path, "path")?;
                let entry = self
                    .store
                    .import_artifact(
                        &id,
                        args.parent.as_deref().unwrap_or(""),
                        &source,
                        ctx.workspace_override.as_deref(),
                        ctx.workspace_fenced,
                        &bot,
                    )
                    .await?;
                Ok(json!({ "entry": entry }))
            }
            SpaceAction::WriteFile => {
                self.store.check_turn_may_change(ctx, &id).await?;
                let path = require_non_empty(args.path, "path")?;
                let content = args
                    .content
                    .ok_or_else(|| AppError::Validation("content is required".into()))?;
                let entry = self
                    .store
                    .write(&id, &path, content, args.expected_modified_at, &bot)
                    .await?;
                Ok(json!({ "entry": entry }))
            }
            SpaceAction::CreateFolder => {
                self.store.check_turn_may_change(ctx, &id).await?;
                let name = require_non_empty(args.name, "name")?;
                let entry = self
                    .store
                    .create_folder(&id, args.parent.as_deref().unwrap_or(""), &name, &bot)
                    .await?;
                Ok(json!({ "entry": entry }))
            }
            SpaceAction::CreateFile => {
                self.store.check_turn_may_change(ctx, &id).await?;
                let name = require_non_empty(args.name, "name")?;
                let kind = args
                    .kind
                    .ok_or_else(|| AppError::Validation("kind is required".into()))?;
                let entry = self
                    .store
                    .create_file(&id, args.parent.as_deref().unwrap_or(""), &name, kind, &bot)
                    .await?;
                Ok(json!({ "entry": entry }))
            }
            SpaceAction::SaveResult => {
                let result = self
                    .store
                    .save_result_for_turn(
                        ctx,
                        &id,
                        ResultRequest {
                            title: args.title,
                            path: args.path,
                            url: args.url,
                            summary: args.summary,
                            manifest_paths: args.manifest_paths.unwrap_or_default(),
                            operation_id: args.operation_id,
                        },
                    )
                    .await?;
                Ok(json!({ "result": result }))
            }
        }
    }
}

#[cfg(test)]
#[path = "spaces_tests.rs"]
mod tests;
