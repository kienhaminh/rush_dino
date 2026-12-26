//! Sound comes from the same revision-checked My Space jobs as video previews.
//! Only the requested listening actions can attach the MP3 to a model call.
use super::{
    acoustics, local_jobs, words, Content, ToolContext, VideoAction, VideoArgs, VideoTool,
};
use rushdino_common::{models::UserAttachment, AppError, Result};
use serde_json::{json, Value};

const MAX_JOINS: usize = 6;

/// Review consecutive edits in order, sharing context across window boundaries.
/// Long uncut stretches can be heard separately without requesting more pictures.
pub(super) fn review_windows(mut joins: &[f64], duration: f64) -> Vec<Value> {
    let mut windows = Vec::new();
    let mut start = 0_f64;
    while let Some(&first) = joins.first() {
        // Reserve three seconds at either end of the 180 second sound page.
        let n = joins
            .iter()
            .take(MAX_JOINS)
            .take_while(|&&t| t - first <= 174.)
            .count();
        let (at, rest) = joins.split_at(n);
        let last = at[n - 1];
        let from = start.max(last - 177.);
        let split = rest
            .first()
            .map_or(duration, |next| ((last + next) * 500.).round() / 1000.);
        let to = (split + 0.5).min(duration).min(from + 180.);
        windows.push(json!({"from":from, "to":to, "at":at}));
        start = (split - 0.5).max(0.);
        joins = rest;
    }
    windows
}

struct Window {
    from: f64,
    to: f64,
    points: Vec<f64>,
}

impl Window {
    fn new(args: &VideoArgs) -> Result<Self> {
        let points = args.at.clone().unwrap_or_default();
        let review = args.action == VideoAction::ReviewJoins;
        if review && !(1..=MAX_JOINS).contains(&points.len()) {
            return Err(AppError::Validation(
                "review_joins needs 1–6 output times in at".into(),
            ));
        }
        if !points.is_empty() && !review && args.action != VideoAction::InspectAudio {
            return Err(AppError::Validation(
                "Use from and to for this sound action".into(),
            ));
        }
        let from = args
            .from
            .unwrap_or_else(|| if review { (points[0] - 3.).max(0.) } else { 0. });
        let limit = if args.action == VideoAction::TranscribeWords {
            words::PAGE
        } else {
            180.
        };
        let end = if review {
            points[points.len() - 1] + 3.
        } else {
            from + limit
        };
        let to = args.to.unwrap_or(end).min(from + limit);
        if !from.is_finite()
            || !to.is_finite()
            || from < 0.
            || to - from < 0.01
            || points.len() > 12
            || points.iter().any(|&p| !(p > from && p < to))
            || points.windows(2).any(|p| p[0] >= p[1])
        {
            return Err(AppError::Validation("Choose an increasing interval of at least 0.01 s. Supply ordered, distinct at times inside one audio page (up to 180 s).".into()));
        }
        Ok(Self { from, to, points })
    }
}

impl VideoTool {
    pub(super) async fn audio(
        &self,
        ctx: &ToolContext,
        space: &str,
        path: &str,
        operation: &str,
        args: VideoArgs,
    ) -> Result<Value> {
        let page = Window::new(&args)?;
        let review = args.action == VideoAction::ReviewJoins;
        let speech = (args.action == VideoAction::TranscribeWords)
            .then(|| words::Worker::configured(args.language.as_deref()))
            .transpose()?;
        let content = Content::Sound {
            from: Some(page.from),
            to: Some(page.to),
        };
        local_jobs::enqueue_content(
            self.store.pool(),
            space,
            path,
            operation,
            content,
            ctx.actor_or_main(),
            ctx.conversation_id.as_deref().unwrap_or_default(),
        )
        .await?;
        let mut job = self.wait(ctx, space, operation).await?;
        if path.to_ascii_lowercase().ends_with(".rdvideo") {
            job["projectPreview"] = json!(true);
        }
        let until = if review { Some(page.to) } else { args.to };
        if job["result"] != "heard" {
            return Ok(Self::describe(ctx, space, job, until));
        }
        let start = job["from"].as_f64().unwrap_or(-1.);
        let end = job["to"].as_f64().unwrap_or(-1.);
        let seconds = job["seconds"].as_f64().unwrap_or(-1.);
        if (start - page.from).abs() > 0.011
            || (end - page.to.min(seconds)).abs() > 0.011
            || end <= start
            || page.points.iter().any(|&p| p >= end || p <= start)
        {
            return Err(AppError::Validation("The sound does not cover the requested times. Check the file length and use a fresh request.".into()));
        }
        // Fetch both parts before using either model slot. A retry must return the pair.
        if review {
            self.join_frames(ctx, space, operation, &page.points, &mut job)
                .await?;
            if job["state"] != "completed" {
                return Ok(Self::describe(ctx, space, job, until));
            }
        }
        let mp3 = local_jobs::brought_file(self.store.pool(), space, operation)
            .await?
            .ok_or_else(|| {
                AppError::Validation(
                    "Sound expired. Request the interval again with a fresh operation_id.".into(),
                )
            })?;
        let pcm = crate::media_extract::decode_audio_pcm16_24k(&mp3, "mp3")
            .await
            .map_err(|why| AppError::Validation(why.into()))?;
        let decoded = pcm.len() as f64 / 48000.;
        if (decoded - (end - start)).abs() > 0.12 {
            return Err(AppError::Validation("Decoded audio length does not match the requested interval. Check the file for a short or delayed audio track.".into()));
        }
        // Encoders may add a few milliseconds of trailing padding. Do not report it as source time.
        let mut pcm = pcm;
        pcm.truncate(((end - start) * 24_000.).round() as usize * 2);
        if let Some(worker) = speech {
            worker.recognize(pcm, start, end, &mut job).await?;
        } else {
            let points = page.points;
            let mut analysis =
                tokio::task::spawn_blocking(move || acoustics::inspect(&pcm, start, &points))
                    .await
                    .map_err(|_| {
                        AppError::Validation("Could not measure this audio interval".into())
                    })?;
            job["result"] = json!("measured");
            if args.action != VideoAction::InspectAudio {
                analysis
                    .as_object_mut()
                    .unwrap()
                    .remove("waveform_peak_dbfs");
                job["audio"] = match &ctx.tool_audio {
                    Some(slot) => {
                        let bytes = mp3.len();
                        slot.set(UserAttachment::Audio {
                            filename: "excerpt.mp3".into(),
                            format: "mp3",
                            mime_type: "audio/mpeg",
                            data: mp3.into(),
                        })
                        .map_err(|_| AppError::Validation("This call already has audio".into()))?;
                        ctx.source_reads.record_outside("space");
                        job["result"] = json!("attached");
                        json!({"attached":true,"bytes":bytes,"format":"audio/mpeg","start":start,"available_for_model_steps":1})
                    }
                    None => {
                        json!({"attached":false,"reason":"No audio input for this model or batch. Measurements only. Try transcribe_words and state what you could not hear."})
                    }
                };
            }
            job["analysis"] = analysis;
        }
        Ok(Self::describe(ctx, space, job, until))
    }

    async fn join_frames(
        &self,
        ctx: &ToolContext,
        space: &str,
        operation: &str,
        points: &[f64],
        job: &mut Value,
    ) -> Result<()> {
        if ctx.tool_image.is_none() {
            job["picture"] =
                json!({"attached":false,"reason":"No image input for this model or batch."});
            return Ok(());
        }
        let id = format!(
            "join-{}",
            rushdino_common::digest::sha256_hex(operation.as_bytes())
        );
        let seconds = job["seconds"].as_f64().unwrap_or_default();
        let at: Vec<_> = points
            .iter()
            .flat_map(|&time| {
                let margin = 0.16_f64.min(time / 2.).min((seconds - time) / 2.);
                [time - margin, time + margin]
            })
            .collect();
        let request = Content::Frames {
            frames: at.len() as u32,
            at,
            from: None,
            to: None,
        };
        local_jobs::enqueue_content(
            self.store.pool(),
            space,
            job["path"].as_str().unwrap_or_default(),
            &id,
            request,
            ctx.actor_or_main(),
            ctx.conversation_id.as_deref().unwrap_or_default(),
        )
        .await?;
        let mut film = self.wait(ctx, space, &id).await?;
        if film["modifiedAt"] != job["modifiedAt"] || film["size"] != job["size"] {
            return Err(AppError::Validation(
                "File changed between audio and picture checks. Review the new export.".into(),
            ));
        }
        if film["state"] != "completed" {
            job["state"] = film["state"].take();
            job["result"] = Value::Null;
        } else if film["result"] == "seen"
            && film["times"]
                .as_array()
                .is_some_and(|times| times.len() == points.len() * 2)
        {
            self.show(ctx, space, &id, &mut film).await?;
            for key in ["picture", "times", "columns"] {
                job[key] = film[key].take();
            }
        } else {
            job["picture"] = json!({"attached":false,"reason":film["reason"].as_str().unwrap_or("Missing join pictures. Use look to check them separately.")});
        }
        Ok(())
    }
}
