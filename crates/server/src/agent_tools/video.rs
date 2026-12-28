//! Inspect, cut and check videos on the linked computer. An unfinished job resumes by operation ID.
mod acoustics;
mod audio;
mod words;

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
        local_jobs::{self, Content, Creation, CutAspect, Segment, MAX_FRAMES},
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
    /// Send a bounded sound excerpt directly to this turn's audio-capable model.
    ListenAudio,
    /// Run local speech recognition with per-word times and confidence.
    TranscribeWords,
    /// Measure levels, pauses and waveform without sending audio to a model.
    InspectAudio,
    /// Hear an exported interval and see both sides of each supplied edit.
    ReviewJoins,
    /// Save the whole sound of a video as an .m4a file beside it.
    ExtractAudio,
    /// Set the retouch of the faces in a .rdvideo project.
    Retouch,
    /// Create a new .rdvideo project from source intervals.
    Cut,
    /// Decode a video file and find intervals worth inspecting.
    Verify,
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
    /// Spoken language for transcribe_words, e.g. vi. Default auto-detect.
    pub language: Option<String>,
    /// Compact timing observations from the preceding clip, kept in the call history.
    #[schemars(length(max = 2400))]
    pub observations: Option<String>,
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
    /// Source ranges in playback order (cut).
    #[schemars(length(min = 1, max = 50))]
    pub segments: Option<Vec<Segment>>,
    /// Output aspect (cut).
    pub aspect: Option<CutAspect>,
    /// Spoken phrases in final output seconds (cut).
    #[schemars(length(max = 200))]
    pub captions: Option<Vec<rushdino_video::TimedText>>,
    /// Top text in final output seconds (cut).
    #[schemars(length(max = 200))]
    pub titles: Option<Vec<rushdino_video::TimedText>>,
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
    matches!(
        args["action"].as_str(),
        Some(
            "look"
                | "transcribe"
                | "verify"
                | "listen_audio"
                | "transcribe_words"
                | "inspect_audio"
                | "review_joins"
        )
    )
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

    fn allows_read_only(&self, args: &Value) -> bool {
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
        let mut job = self.run(ctx, args).await?;
        // Keep precise seconds for edits and give the model a clock for reporting the full length.
        if let Some(seconds) = job["seconds"].as_f64().or_else(|| job["duration"].as_f64()) {
            job["durationClock"] = json!(duration_clock(seconds));
        }
        Ok(snake_case_keys(job))
    }
}

fn duration_clock(seconds: f64) -> String {
    let total = seconds.round() as u64;
    let end = format!("{:02}:{:02}", total / 60 % 60, total % 60);
    if total >= 3600 {
        format!("{:02}:{end}", total / 3600)
    } else {
        end
    }
}

impl VideoTool {
    async fn run(&self, ctx: &ToolContext, args: VideoArgs) -> Result<Value> {
        let space = self.store.space_for_turn(ctx, None).await?;
        match args.action {
            VideoAction::Look
            | VideoAction::Transcribe
            | VideoAction::Verify
            | VideoAction::ListenAudio
            | VideoAction::TranscribeWords
            | VideoAction::InspectAudio
            | VideoAction::ReviewJoins => {
                self.store.check_turn_may_read(ctx, &space).await?;
            }
            VideoAction::ExtractAudio | VideoAction::Retouch | VideoAction::Cut => {
                self.store.check_turn_may_change(ctx, &space).await?;
            }
        }
        let bot = ctx.actor();
        let chat = ctx.conversation_id.as_deref().unwrap_or_default();
        if chat.trim().is_empty() {
            return Err(AppError::Validation("Local content requires a chat".into()));
        }
        if args
            .observations
            .as_deref()
            .is_some_and(|notes| notes.chars().count() > 2400)
        {
            return Err(AppError::Validation(
                "Keep observations to 2400 characters per clip".into(),
            ));
        }
        if args.language.is_some() && args.action != VideoAction::TranscribeWords {
            return Err(AppError::Validation(
                "language only applies to transcribe_words".into(),
            ));
        }
        let path = require_non_empty(Some(args.path.clone()), "path")?;
        let operation = args
            .operation_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let pool = self.store.pool();
        if args.action != VideoAction::Cut
            && (args.segments.is_some()
                || args.aspect.is_some()
                || args.captions.is_some()
                || args.titles.is_some())
        {
            return Err(AppError::Validation(
                "segments, aspect, captions and titles only apply to cut".into(),
            ));
        }
        let content = match args.action {
            VideoAction::ListenAudio
            | VideoAction::TranscribeWords
            | VideoAction::InspectAudio
            | VideoAction::ReviewJoins => {
                return self.audio(ctx, &space, &path, &operation, args).await;
            }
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
            VideoAction::Verify => Content::Verify {
                from: args.from,
                to: args.to,
            },
            VideoAction::ExtractAudio => Content::Extract,
            VideoAction::Retouch | VideoAction::Cut => {
                let timing = args.segments.as_deref().and_then(Segment::timing);
                let change = if args.action == VideoAction::Cut {
                    if args.from.is_some()
                        || args.to.is_some()
                        || args.levels.is_some()
                        || args.clip.is_some()
                    {
                        return Err(AppError::Validation("For cut, set from and to inside each segment. Retouch the new project separately.".into()));
                    }
                    Creation::Cut {
                        segments: args
                            .segments
                            .ok_or_else(|| AppError::Validation("cut requires segments".into()))?,
                        aspect: args.aspect,
                        captions: args.captions,
                        titles: args.titles,
                    }
                } else {
                    retouch(args.clip, args.levels)?
                };
                local_jobs::enqueue_create(pool, &space, &path, &operation, change, bot, chat)
                    .await?;
                let mut job = self.finish(ctx, &space, &operation, None).await?;
                if let Some((times, duration)) =
                    timing.filter(|_| job["state"] == "completed" && job["result"] == path)
                {
                    if let Some(seconds) = duration {
                        job["duration"] = json!(seconds);
                        job["reviewWindows"] = json!(audio::review_windows(&times, seconds));
                    }
                    job["joinTimes"] = json!(times);
                }
                return Ok(job);
            }
        };
        local_jobs::enqueue_for_turn(pool, &space, &path, &operation, content, ctx).await?;
        self.finish(ctx, &space, &operation, args.to).await
    }

    /// Waits for the operator's computer and hands over what it brought.
    async fn finish(
        &self,
        ctx: &ToolContext,
        space: &str,
        operation: &str,
        until: Option<f64>,
    ) -> Result<Value> {
        let mut job = self.wait(ctx, space, operation).await?;
        match (job["state"].as_str(), job["result"].as_str()) {
            (Some("completed"), Some("seen")) => self.show(ctx, space, operation, &mut job).await?,
            (Some("completed"), Some("heard")) => {
                self.write_down(space, operation, &mut job).await?;
            }
            _ => {}
        }
        Ok(Self::describe(ctx, space, job, until))
    }

    async fn wait(&self, ctx: &ToolContext, space: &str, operation: &str) -> Result<Value> {
        let pool = self.store.pool();
        let started = Instant::now();
        loop {
            let job = local_jobs::wait_for_job_completion(
                pool,
                space,
                operation,
                ctx.actor(),
                ctx.conversation_id.as_deref().unwrap_or_default(),
                ctx.mission_id.as_deref(),
                ANSWER.as_millis() as u64,
            )
            .await?;
            if job["state"] != "running" || started.elapsed() >= WORK {
                return Ok(job);
            }
        }
    }

    fn describe(ctx: &ToolContext, space: &str, mut job: Value, until: Option<f64>) -> Value {
        match job["state"].as_str() {
            Some("waiting_for_device") => {
                job["reason"] = json!("The operator's computer has not answered. Call again with this operation_id and the same arguments. If it stays so, the computer is offline, its settings keep bots out of My Space, or its RushDino app needs an update.");
            }
            Some("running") => {
                job["reason"] = json!("The operator's computer is still on it. Call again with this operation_id and the same arguments.");
            }
            _ => {}
        }
        if let (Some(to), Some(seconds)) = (job["to"].as_f64(), job["seconds"].as_f64()) {
            if to < seconds && until.is_none_or(|end| to < end) {
                job["nextFrom"] = json!(to);
            }
        }
        spotlight_read_result(ctx, &mut job);
        attach_space_link(space, &mut job, true);
        job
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
