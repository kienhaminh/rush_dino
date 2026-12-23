//! Looking at the videos in My Space, taking their sound and retouching video projects. The
//! operator's computer does the work; a job left unfinished is taken up again with its
//! `operation_id`.
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use rushdino_agent::{snake_case_keys, ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::{AppError, Result};
use rushdino_video::Retouch;

use super::{
    require_non_empty,
    spaces::{attach_space_link, reaches_spaces, spotlight_read_result},
};
use crate::{
    audio_transcribe::AudioTranscriptionService,
    spaces::{
        local_jobs::{self, Content, Creation, MAX_FRAMES},
        SpaceStore,
    },
};

/// Frames one look shows when the call does not say.
const FRAMES: u32 = 6;
/// How long a call waits for a computer that has not answered.
const ANSWER: Duration = Duration::from_secs(10);
/// How long it waits for one that is on it: a picture is only shown with the call that asked.
const WORK: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VideoAction {
    /// See frames of a video or a .rdvideo project.
    Look,
    /// Read what is said in a video or sound file.
    Transcribe,
    /// Save the whole sound of a video as an .m4a file beside it.
    ExtractAudio,
    /// Set the retouch of the faces in a .rdvideo project.
    Retouch,
}

/// New amounts in percent; 0 turns a tool off.
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all(serialize = "camelCase"))]
pub struct RetouchLevels {
    /// Smooth skin
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub smooth: Option<f64>,
    /// Even skin tone
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub even: Option<f64>,
    /// Fade blemishes
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub blemishes: Option<f64>,
    /// Brighten skin
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub brighten: Option<f64>,
    /// Lighten dark circles
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub dark_circles: Option<f64>,
    /// Soften smile lines
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub smile_lines: Option<f64>,
    /// Brighten eyes
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub bright_eyes: Option<f64>,
    /// Whiten teeth
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub white_teeth: Option<f64>,
    /// Slimmer face; below 0 wider
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = -50, max = 50))]
    pub slim: Option<f64>,
    /// Narrower jaw
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub jaw: Option<f64>,
    /// Longer chin; below 0 shorter
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = -50, max = 50))]
    pub chin: Option<f64>,
    /// Bigger eyes
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub eye_size: Option<f64>,
    /// Slimmer nose
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 100))]
    pub slim_nose: Option<f64>,
    /// Bigger mouth; below 0 smaller
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = -50, max = 50))]
    pub mouth_size: Option<f64>,
    /// More of a smile; below 0 less
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = -50, max = 50))]
    pub smile: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoArgs {
    /// Operation to run
    pub action: VideoAction,
    /// Path relative to My Space, e.g. Clips/talk.mp4
    pub path: String,
    /// Seconds to show a frame of (look)
    #[schemars(length(max = 12))]
    pub at: Option<Vec<f64>>,
    /// Second to start from (look without at, transcribe; default 0)
    pub from: Option<f64>,
    /// Second to stop at (look without at, transcribe; default the end)
    pub to: Option<f64>,
    /// How many frames to spread evenly between from and to (look without at; default 6)
    #[schemars(range(min = 1, max = 12))]
    pub frames: Option<u32>,
    /// Which clip of the project to change, counted from 1 as in the clips look reports (retouch;
    /// default every clip)
    #[schemars(range(min = 1))]
    pub clip: Option<u32>,
    /// New amounts in percent (retouch); a tool left out keeps its amount and 0 turns it off
    pub levels: Option<RetouchLevels>,
    /// From an unfinished answer, to go on with that request
    pub operation_id: Option<String>,
}

pub struct VideoTool {
    store: SpaceStore,
    audio_transcriber: Option<Arc<AudioTranscriptionService>>,
}

impl VideoTool {
    pub(crate) fn new(
        store: SpaceStore,
        audio_transcriber: Option<Arc<AudioTranscriptionService>>,
    ) -> Self {
        Self {
            store,
            audio_transcriber,
        }
    }
}

fn only_reads(args: &Value) -> bool {
    matches!(args["action"].as_str(), Some("look" | "transcribe"))
}

#[async_trait]
impl TypedTool for VideoTool {
    type Args = VideoArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::VIDEO;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Registered)
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        reaches_spaces(ctx)
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        only_reads(args)
    }

    fn allows_in_read_only_subagent(&self, args: &Value) -> bool {
        only_reads(args)
    }

    fn blocks_provisional_routine(&self, args: &Value) -> bool {
        !only_reads(args)
    }

    /// Going on with a request asks how far it is.
    fn is_status_poll(&self, args: &Value) -> bool {
        args["operation_id"].is_string()
    }

    async fn call(&self, ctx: &ToolContext, args: VideoArgs) -> Result<Value> {
        self.run(ctx, args).await.map(snake_case_keys)
    }
}

impl VideoTool {
    async fn run(&self, ctx: &ToolContext, args: VideoArgs) -> Result<Value> {
        let space = self.store.space_for_turn(ctx, None).await?;
        match args.action {
            VideoAction::Look | VideoAction::Transcribe => {
                self.store.check_turn_may_read(ctx, &space).await?;
            }
            VideoAction::ExtractAudio | VideoAction::Retouch => {
                self.store.check_turn_may_change(ctx, &space).await?;
            }
        }
        let bot = ctx.actor_or_main();
        let chat = ctx.conversation_id.as_deref().unwrap_or_default();
        if chat.trim().is_empty() {
            return Err(AppError::Validation("Local content requires a chat".into()));
        }
        let path = require_non_empty(Some(args.path), "path")?;
        let operation = args
            .operation_id
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let pool = self.store.pool();
        let content = match args.action {
            VideoAction::Look => Content::Frames {
                at: args.at.unwrap_or_default(),
                frames: args.frames.unwrap_or(FRAMES),
                from: args.from,
                to: args.to,
            },
            VideoAction::Transcribe => Content::Sound {
                from: args.from,
                to: args.to,
            },
            VideoAction::ExtractAudio => Content::Extract,
            VideoAction::Retouch => {
                let retouch = retouch(args.clip, args.levels)?;
                local_jobs::enqueue_create(pool, &space, &path, &operation, retouch, bot, chat)
                    .await?;
                return self.finish(ctx, &space, &operation).await;
            }
        };
        local_jobs::enqueue_content(pool, &space, &path, &operation, content, bot, chat).await?;
        self.finish(ctx, &space, &operation).await
    }

    /// Waits for the operator's computer and hands over what it brought.
    async fn finish(&self, ctx: &ToolContext, space: &str, operation: &str) -> Result<Value> {
        let pool = self.store.pool();
        let started = Instant::now();
        let mut job = loop {
            let job = local_jobs::wait_for_job_completion(
                pool,
                space,
                operation,
                ctx.actor_or_main(),
                ctx.conversation_id.as_deref().unwrap_or_default(),
                ctx.mission_id.as_deref(),
                ANSWER.as_millis() as u64,
            )
            .await?;
            if job["state"] != "running" || started.elapsed() >= WORK {
                break job;
            }
        };
        match (job["state"].as_str(), job["result"].as_str()) {
            (Some("completed"), Some("seen")) => self.show(ctx, space, operation, &mut job).await?,
            (Some("completed"), Some("heard")) => {
                self.write_down(space, operation, &mut job).await?;
            }
            (Some("waiting_for_device"), _) => {
                job["reason"] = json!("The operator's computer has not answered. Call again with this operation_id and the same arguments. If it stays so, the computer is offline, its settings keep bots out of My Space, or its RushDino app needs an update.");
            }
            (Some("running"), _) => {
                job["reason"] = json!("The operator's computer is still on it. Call again with this operation_id and the same arguments.");
            }
            _ => {}
        }
        if let (Some(to), Some(seconds)) = (job["to"].as_f64(), job["seconds"].as_f64()) {
            if to < seconds {
                job["nextFrom"] = json!(to);
            }
        }
        job["operationId"] = json!(operation);
        spotlight_read_result(ctx, &mut job);
        attach_space_link(space, &mut job, true);
        Ok(job)
    }

    async fn show(
        &self,
        ctx: &ToolContext,
        space: &str,
        operation: &str,
        job: &mut Value,
    ) -> Result<()> {
        let picture = local_jobs::brought_file(self.store.pool(), space, operation).await?;
        job["picture"] = match picture {
            Some(picture) if ctx.tool_image.is_some() => {
                super::vision::attach(ctx, move || Ok(picture)).await?
            }
            _ => {
                json!({"attached": false, "reason": "This model cannot be shown pictures here. Say that you have not seen the video."})
            }
        };
        Ok(())
    }

    /// Turns the sound into text, once however often the call is repeated.
    async fn write_down(&self, space: &str, operation: &str, job: &mut Value) -> Result<()> {
        let pool = self.store.pool();
        let Some(audio) = local_jobs::brought_file(pool, space, operation).await? else {
            return Ok(());
        };
        let said = match &self.audio_transcriber {
            Some(service) => service.transcribe(&audio, "mp3").await,
            None => Err("No audio transcription provider is connected.".to_owned()),
        };
        match said {
            Ok(text) => {
                let text = format!("text:{text}");
                local_jobs::keep_transcript(pool, space, operation, &text).await?;
                job["result"] = json!(text);
            }
            Err(why) => job["reason"] = json!(why),
        }
        Ok(())
    }
}

/// The change the device makes, refused here when an amount is out of range.
fn retouch(clip: Option<u32>, levels: Option<RetouchLevels>) -> Result<Creation<'static>> {
    let levels = match serde_json::to_value(levels.unwrap_or_default()) {
        Ok(Value::Object(levels)) if !levels.is_empty() => levels,
        _ => {
            return Err(AppError::Validation(
                "levels is required: name at least one tool".into(),
            ))
        }
    };
    Retouch::default()
        .changed(levels.clone())
        .map_err(AppError::Validation)?;
    let clip = match clip {
        Some(0) => return Err(AppError::Validation("clips are counted from 1".into())),
        clip => clip.map(|clip| clip - 1),
    };
    Ok(Creation::Retouch { clip, levels })
}

const _: () = assert!(FRAMES as usize <= MAX_FRAMES);

#[cfg(test)]
#[path = "video_tests.rs"]
mod tests;
