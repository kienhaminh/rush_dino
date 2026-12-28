//! Optional local recognition. Only the operator configures the interpreter and model.
//! A call can supply a language code and audio, never a file name or Python source.
use crate::media_extract::{read_bounded_file, run_bounded};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fmt::Write as _, path::Path};

pub(super) const PAGE: f64 = 45.;
const MAX_OUTPUT: usize = 512 * 1024;
const SETUP: &str = concat!(
    "Local word times need RUSHDINO_WHISPER_PYTHON (absolute Python path with faster-whisper) ",
    "and RUSHDINO_WHISPER_MODEL (absolute local model directory) on the server. ",
    "Use listen_audio for direct listening."
);

#[derive(Deserialize)]
struct Word {
    text: String,
    start: f64,
    end: f64,
    probability: f64,
}
#[derive(Deserialize)]
struct Transcript {
    language: String,
    words: Vec<Word>,
    unrecognized_intervals: Vec<[f64; 2]>,
}

pub(super) struct Worker {
    python: String,
    model: String,
    language: String,
}

impl Worker {
    pub(super) fn configured(language: Option<&str>) -> Result<Self> {
        let language = language.unwrap_or("auto").to_ascii_lowercase();
        if language != "auto"
            && (!(2..=3).contains(&language.len())
                || !language.bytes().all(|b| b.is_ascii_lowercase()))
        {
            return Err(AppError::Validation(
                "Use a two or three letter spoken language code such as vi, or auto".into(),
            ));
        }
        let python = std::env::var("RUSHDINO_WHISPER_PYTHON").unwrap_or_default();
        let model = std::env::var("RUSHDINO_WHISPER_MODEL").unwrap_or_default();
        if !Path::new(&python).is_absolute()
            || !Path::new(&python).is_file()
            || !Path::new(&model).is_absolute()
            || !["model.bin", "tokenizer.json"]
                .iter()
                .all(|file| Path::new(&model).join(file).is_file())
        {
            return Err(AppError::Validation(SETUP.into()));
        }
        Ok(Self {
            python,
            model,
            language,
        })
    }

    pub(super) async fn recognize(
        &self,
        pcm: Vec<u8>,
        from: f64,
        to: f64,
        job: &mut Value,
    ) -> Result<()> {
        static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let _permit = SLOT
            .acquire()
            .await
            .map_err(|_| AppError::Validation("Local speech recognition stopped".into()))?;
        let dir = tempfile::tempdir()?;
        let input = dir.path().join("voice.pcm");
        let output = dir.path().join("words.json");
        tokio::fs::write(&input, pcm).await?;
        let mode = if to - from <= 20. { "detail" } else { "scan" };
        let args = [
            "-I".as_ref(),
            "-B".as_ref(),
            "-c".as_ref(),
            include_str!("words.py").as_ref(),
            self.model.as_ref(),
            self.language.as_ref(),
            mode.as_ref(),
        ];
        run_bounded(&self.python, &args, &output, Some(&input), 240, (MAX_OUTPUT+1) as u64)
            .await.map_err(|_| {
                AppError::Validation(
                    "Local word recognition failed. Check faster-whisper and the language, or try a shorter interval.".into()
                )
            })?;
        let bytes = read_bounded_file(&output, MAX_OUTPUT).map_err(|_| {
            AppError::Validation("Word list too large. Try a shorter interval.".into())
        })?;
        let transcript: Transcript = serde_json::from_slice(&bytes)
            .map_err(|_| AppError::Validation("Invalid local recognition output".into()))?;
        transcript.apply(job, from, to, mode)
    }
}

impl Transcript {
    fn apply(self, job: &mut Value, from: f64, to: f64, mode: &str) -> Result<()> {
        let mut text = String::new();
        let span = |start: f64, end: f64| (from + start).min(to)..(from + end).min(to);
        let mut last = 0.;
        for word in &self.words {
            let range = span(word.start, word.end);
            if word.start < last
                || word.end > to - from + 0.12
                || !(0.0..=1.0).contains(&word.probability)
                || range.is_empty()
            {
                return Err(AppError::Validation(
                    "Invalid word times in local recognition output".into(),
                ));
            }
            last = word.end;
            writeln!(
                text,
                "{:.3} {:.3} {:.2} {}",
                range.start,
                range.end,
                word.probability,
                word.text.replace(['\r', '\n'], " ")
            )
            .unwrap();
        }
        let gaps: Vec<_> = self
            .unrecognized_intervals
            .iter()
            .filter_map(|&[start, end]| {
                let range = span(start.max(0.), end);
                (!range.is_empty()).then_some([range.start, range.end])
            })
            .collect();
        job["language"] = json!(self.language);
        job["mode"] = json!(mode);
        job["wordCount"] = json!(self.words.len());
        job["unrecognizedIntervals"] = json!(gaps);
        job["columns"] = json!(["start_seconds", "end_seconds", "probability", "word"]);
        job["result"] = json!(format!("text:{text}"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn word_times_and_missed_speech_follow_the_source_clock() {
        let mut job = json!({});
        let transcript: Transcript = serde_json::from_value(json!({"language":"vi","words":[
            {"text":"Rồi","start":0.0,"end":0.2,"probability":0.9},
            {"text":"rồi","start":1.0,"end":1.502,"probability":0.8}
        ],"unrecognized_intervals":[[0.3,0.6]]}))
        .unwrap();
        transcript.apply(&mut job, 90., 91.5, "detail").unwrap();
        assert_eq!(
            job["result"],
            "text:90.000 90.200 0.90 Rồi\n91.000 91.500 0.80 rồi\n"
        );
        assert_eq!(job["unrecognizedIntervals"], json!([[90.3, 90.6]]));
        assert!(Worker::configured(Some("../vi")).is_err());
    }
}
