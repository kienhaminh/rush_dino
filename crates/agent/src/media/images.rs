//! Image generation an agent or the operator runs with `rushdino image generate`: one image from
//! a text prompt, saved in a pinned Space, channel bot workspace, or runtime `documents/images`. Auto tries OpenAI OAuth
//! through Codex, then Antigravity Google sign-in, then a Gemini API key when a backend is
//! unavailable or denies auth or quota; a named backend never switches.
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use rushdino_common::{
    provider_failure::ProviderFailure, service_usage::ServiceUsageStore, AppError, Result,
};

use crate::{
    caller::Caller,
    system_broker::{ImageGenerationRequest, SharedImageGenerator},
};

#[path = "images_routing.rs"]
mod routing;

pub const RESOLUTIONS: [&str; 3] = ["1K", "2K", "4K"];
pub const ASPECT_RATIOS: [&str; 10] = [
    "1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9",
];
pub const PROVIDERS: [&str; 4] = ["auto", "codex", "antigravity", "gemini"];

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageRequest {
    pub prompt: String,
    /// Output name in snake_case, no extension; the saved file is `<timestamp>-<name>.png`.
    pub name: String,
    /// `auto` (the default), `codex`, `antigravity` or `gemini`.
    #[serde(default)]
    pub provider: Option<String>,
    /// `1K` (the default), `2K` or `4K`.
    #[serde(default)]
    pub resolution: Option<String>,
    #[serde(default)]
    pub aspect_ratio: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedImage {
    /// Digest of the backend bytes, captured before the file is exposed.
    #[serde(skip)]
    pub(crate) digest: [u8; 32],
    /// The backend that made it: `codex`, `antigravity` or `gemini`.
    pub provider: &'static str,
    pub path: PathBuf,
    /// Text the model returned alongside the image.
    pub notes: Vec<String>,
    /// Why each earlier backend was skipped under `auto`.
    pub fallback: Vec<String>,
}

/// Images created during one channel turn, held only in trusted runtime memory.
#[derive(Default)]
pub struct GeneratedChannelImages(Mutex<std::collections::HashMap<PathBuf, [u8; 32]>>);

impl GeneratedChannelImages {
    pub fn record(&self, path: PathBuf, digest: [u8; 32]) {
        if let Ok(mut images) = self.0.lock() {
            images.insert(path, digest);
        }
    }

    pub fn digest(&self, path: &Path) -> Option<[u8; 32]> {
        self.0.lock().ok()?.get(path).copied()
    }
}

/// Optional durable sink that mirrors non-fenced generated images (e.g. to S3 object storage).
#[async_trait::async_trait]
pub trait ImageArtifactSink: Send + Sync {
    async fn store_image(&self, key: &str, bytes: Vec<u8>) -> Result<()>;
}

pub struct ImageGenerator {
    api_key: Option<String>,
    images_dir: PathBuf,
    runtime_home: Option<PathBuf>,
    endpoint: String,
    usage_store: Option<Arc<ServiceUsageStore>>,
    image_broker: Option<SharedImageGenerator>,
    artifact_sink: Option<Arc<dyn ImageArtifactSink>>,
}

/// Longest one Gemini request may take.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(180);
const DEFAULT_ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.1-flash-image-preview:generateContent";

impl ImageGenerator {
    pub fn new(api_key: Option<String>, images_dir: PathBuf) -> Self {
        Self {
            api_key,
            images_dir,
            runtime_home: None,
            endpoint: DEFAULT_ENDPOINT.to_owned(),
            usage_store: None,
            image_broker: None,
            artifact_sink: None,
        }
    }

    pub fn with_artifact_sink(mut self, sink: Arc<dyn ImageArtifactSink>) -> Self {
        self.artifact_sink = Some(sink);
        self
    }

    pub fn with_runtime_home(mut self, home: PathBuf) -> Self {
        self.runtime_home = Some(home);
        self
    }

    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    pub fn with_usage_store(mut self, usage_store: Arc<ServiceUsageStore>) -> Self {
        self.usage_store = Some(usage_store);
        self
    }

    pub fn with_image_broker(mut self, broker: SharedImageGenerator) -> Self {
        self.image_broker = Some(broker);
        self
    }

    /// Generates one image for `caller` (none for the operator).
    pub async fn generate(
        &self,
        request: ImageRequest,
        caller: Option<&Caller>,
    ) -> Result<GeneratedImage> {
        if caller.is_some_and(Caller::reads_only) {
            return Err(AppError::Refused {
                kind: rushdino_common::error::RefusalKind::Forbidden,
                code: crate::caller::READ_ONLY,
                message: "background sessions cannot generate images".into(),
            });
        }
        let destination =
            ImageDestination::new(&self.images_dir, self.runtime_home.as_deref(), caller)?;
        let prompt = request.prompt.trim();
        if prompt.is_empty() {
            return Err(AppError::Validation("prompt is required".to_owned()));
        }
        let name = request.name.trim();
        if name.is_empty() || name.len() > 120 {
            return Err(AppError::Validation("name is required".to_owned()));
        }
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(AppError::Validation(
                "invalid name: use letters, digits and underscores".to_owned(),
            ));
        }
        let resolution = request.resolution.as_deref().unwrap_or("1K");
        if !RESOLUTIONS.contains(&resolution) {
            return Err(AppError::Validation(format!(
                "invalid resolution: {resolution}"
            )));
        }
        let aspect_ratio = request.aspect_ratio.as_deref();
        if let Some(ratio) = aspect_ratio {
            if !ASPECT_RATIOS.contains(&ratio) {
                return Err(AppError::Validation(format!(
                    "invalid aspect_ratio: {ratio}"
                )));
            }
        }
        let provider = request.provider.as_deref().unwrap_or("auto");
        if !PROVIDERS.contains(&provider) {
            return Err(AppError::Validation(format!(
                "invalid image provider: {provider}"
            )));
        }
        let request = ImageGenerationRequest {
            prompt: prompt.to_owned(),
            resolution: resolution.to_owned(),
            aspect_ratio: aspect_ratio.map(str::to_owned),
            run_id: caller.and_then(|caller| caller.run.clone()),
        };
        let result = if provider == "auto" {
            self.generate_auto(&request, name, &destination).await
        } else {
            self.generate_provider(provider, &request, name, &destination)
                .await
        }?;
        if !destination.fenced {
            if let Some(sink) = &self.artifact_sink {
                if let Some(filename) = result.path.file_name().and_then(|n| n.to_str()) {
                    match tokio::fs::read(&result.path).await {
                        Ok(bytes) => {
                            let key = format!("generated/{filename}");
                            if let Err(err) = sink.store_image(&key, bytes).await {
                                tracing::warn!(%key, %err, "failed to mirror generated image to object storage");
                            }
                        }
                        Err(err) => {
                            tracing::warn!(path = %result.path.display(), %err, "failed to read generated image for object storage mirror");
                        }
                    }
                }
            }
        }
        Ok(result)
    }
}

impl ImageGenerator {
    async fn generate_gemini(
        &self,
        api_key: &str,
        prompt: &str,
        resolution: &str,
        aspect_ratio: Option<&str>,
        filename: &str,
        destination: &ImageDestination,
    ) -> Result<GeneratedImage> {
        let trace = crate::tracing::scope::current();
        let mut image_config = json!({ "imageSize": resolution });
        if let Some(ratio) = aspect_ratio {
            image_config["aspectRatio"] = json!(ratio);
        }

        let body = json!({
            "contents": [{ "parts": [{ "text": prompt }] }],
            "generationConfig": {
                "responseModalities": ["TEXT", "IMAGE"],
                "imageConfig": image_config
            }
        });

        let client = reqwest::Client::new();
        let response = client
            .post(&self.endpoint)
            .header("x-goog-api-key", api_key)
            .json(&body)
            .send()
            .await;
        if let Some(trace) = trace {
            trace.record_bot_service("provider:google").await;
        }
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                if let Some(usage_store) = &self.usage_store {
                    usage_store.record("gemini", "generate_content", None).await;
                }
                return Err(AppError::ProviderFailed(ProviderFailure::request(
                    &error,
                    CALL_TIMEOUT,
                )));
            }
        };
        if !response.status().is_success() {
            let status = response.status();
            let body: String = response
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(300)
                .collect();
            return Err(AppError::ProviderFailed(ProviderFailure::http(
                status, &body,
            )));
        }
        let usage_id = if let Some(usage_store) = &self.usage_store {
            Some(
                usage_store
                    .record_pending("gemini", "generate_content")
                    .await,
            )
        } else {
            None
        };
        let response: Value = response
            .json()
            .await
            .map_err(|error| AppError::Agent(format!("image response parse error: {error}")))?;
        if let (Some(usage_store), Some(usage_id)) = (&self.usage_store, usage_id) {
            usage_store
                .set_estimated_cost(usage_id, gemini_image_cost(&response))
                .await;
        }

        let parts = response
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
            .ok_or_else(|| AppError::Agent("no image returned by model".to_owned()))?;

        let mut text_lines: Vec<String> = Vec::new();

        for part in parts {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                text_lines.push(text.to_owned());
                continue;
            }

            if let Some(inline_data) = part.get("inlineData") {
                let mime = inline_data
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !mime.starts_with("image/") {
                    tracing::warn!("image generation: unexpected mimeType '{mime}', skipping part");
                    continue;
                }

                let data_str = inline_data
                    .get("data")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::Agent("inlineData missing data field".to_owned()))?;

                let bytes = BASE64
                    .decode(data_str)
                    .map_err(|e| AppError::Agent(format!("failed to decode image data: {e}")))?;

                let output_path = destination.save(filename, &bytes)?;
                return Ok(GeneratedImage {
                    provider: "gemini",
                    digest: Sha256::digest(&bytes).into(),
                    path: output_path,
                    notes: text_lines,
                    fallback: Vec::new(),
                });
            }
        }

        Err(AppError::Agent("no image returned by model".to_owned()))
    }
}

/// The destination is derived only from the trusted caller, never image arguments.
struct ImageDestination {
    root: PathBuf,
    mission: Option<String>,
    fenced: bool,
    #[cfg(unix)]
    identity: Option<(u64, u64)>,
}

impl ImageDestination {
    fn new(
        default_root: &Path,
        runtime_home: Option<&Path>,
        caller: Option<&Caller>,
    ) -> Result<Self> {
        let fenced_caller = caller.filter(|caller| caller.workspace_fenced);
        let (root, mission, fenced) = if let Some(caller) = fenced_caller {
            if crate::channel_turn::channel_of_context(&caller.context()).is_some() {
                return Err(AppError::Validation(
                    "a turn from an outside channel cannot change Space files".into(),
                ));
            }
            let root = caller
                .workspace
                .as_deref()
                .ok_or_else(|| AppError::Validation("Space workspace is missing".into()))?;
            let mission = caller
                .mission_id
                .clone()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| AppError::Validation("Space mission is missing".into()))?;
            (PathBuf::from(root), Some(mission), true)
        } else if let Some(caller) = caller
            .filter(|caller| crate::channel_turn::channel_of_context(&caller.context()).is_some())
        {
            let home = runtime_home
                .ok_or_else(|| AppError::Validation("image home is unavailable".into()))?;
            let workspace = caller.workspace.as_deref().map(Path::new);
            let root = crate::channel_turn::channel_workspace(
                home,
                &caller.actor,
                workspace,
                caller.context().is_main(),
            )?;
            (root, None, true)
        } else {
            (default_root.to_path_buf(), None, false)
        };
        #[cfg(unix)]
        let identity = if fenced {
            use std::os::unix::fs::MetadataExt;
            let metadata = std::fs::metadata(&root)?;
            Some((metadata.dev(), metadata.ino()))
        } else {
            None
        };
        let destination = Self {
            root,
            mission,
            fenced,
            #[cfg(unix)]
            identity,
        };
        if fenced {
            destination.check_root()?;
        }
        Ok(destination)
    }

    fn check_root(&self) -> Result<()> {
        if self.fenced {
            crate::space_binding::ensure_live(self.mission.as_deref())?;
            let canonical = self.root.canonicalize().map_err(|error| {
                AppError::Validation(format!("Space folder is unavailable: {error}"))
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let metadata = std::fs::metadata(&canonical)?;
                if Some((metadata.dev(), metadata.ino())) != self.identity {
                    return Err(AppError::Validation(
                        "Space folder was replaced or is unavailable".into(),
                    ));
                }
            }
            if canonical != self.root || !canonical.is_dir() {
                return Err(AppError::Validation(
                    "Space folder was replaced or is unavailable".into(),
                ));
            }
        }
        Ok(())
    }

    fn save(&self, name: &str, bytes: &[u8]) -> Result<PathBuf> {
        if !self.fenced {
            std::fs::create_dir_all(&self.root)?;
        }
        self.check_root()?;
        let timestamp = Utc::now().format("%Y-%m-%d-%H-%M-%S-%f").to_string();
        let filename = format!("{timestamp}-{name}.png");
        let path = self.root.join(&filename);
        if self.fenced {
            crate::space_binding::check_write(&self.root, &path)?;
        }
        self.save_new(&filename, bytes)?;
        Ok(path)
    }

    #[cfg(unix)]
    fn save_new(&self, filename: &str, bytes: &[u8]) -> Result<()> {
        use std::os::{
            fd::{AsRawFd, FromRawFd},
            unix::fs::{MetadataExt, OpenOptionsExt},
        };
        let root = std::fs::File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NONBLOCK)
            .open(&self.root)?;
        let root_metadata = root.metadata()?;
        let current = std::fs::metadata(&self.root)?;
        // A path can be swapped back between metadata() and check_root(). Verify the
        // descriptor used for the write against the original fenced directory itself.
        let opened = (root_metadata.dev(), root_metadata.ino());
        if self.identity.is_some_and(|original| opened != original)
            || opened != (current.dev(), current.ino())
        {
            return Err(AppError::Validation("image destination changed".into()));
        }
        self.check_root()?;
        let name = std::ffi::CString::new(filename)
            .map_err(|_| AppError::Validation("invalid image filename".into()))?;
        // SAFETY: The verified directory and NUL-terminated filename live through openat.
        // O_CREAT has its required mode argument, and O_EXCL refuses existing entries.
        let fd = unsafe {
            libc::openat(
                root.as_raw_fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            return Err(AppError::Io(std::io::Error::last_os_error()));
        }
        // SAFETY: openat succeeded and returned a new descriptor owned solely by this File.
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        let result = (|| -> Result<()> {
            file.write_all(bytes)?;
            self.check_root()?;
            let current = std::fs::metadata(&self.root)?;
            if opened != (current.dev(), current.ino()) {
                return Err(AppError::Validation("image destination changed".into()));
            }
            Ok(())
        })();
        if result.is_err() {
            // SAFETY: The same open directory and CString are still live. unlinkat
            // borrows the directory fd and does not close the image file.
            unsafe {
                libc::unlinkat(root.as_raw_fd(), name.as_ptr(), 0);
            }
        }
        result
    }

    #[cfg(not(unix))]
    fn save_new(&self, filename: &str, bytes: &[u8]) -> Result<()> {
        if self.fenced {
            return Err(AppError::Validation(
                "saving images in a Space is unavailable on this platform".into(),
            ));
        }
        let path = self.root.join(filename);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let result = file
            .write_all(bytes)
            .map_err(AppError::Io)
            .and_then(|_| self.check_root());
        if result.is_err() {
            let _ = std::fs::remove_file(path);
        }
        result
    }
}

fn gemini_image_cost(response: &Value) -> Option<f64> {
    let usage = response.get("usageMetadata")?;
    let input_tokens = usage.get("promptTokenCount")?.as_u64()?;
    let candidate_tokens = usage.get("candidatesTokenCount")?.as_u64()?;
    let thinking_tokens = usage.get("thoughtsTokenCount")?.as_u64()?;
    let details = usage.get("candidatesTokensDetails")?.as_array()?;

    let mut output_text_tokens = 0_u64;
    let mut output_image_tokens = 0_u64;
    let mut detail_total = 0_u64;
    for detail in details {
        let tokens = detail.get("tokenCount")?.as_u64()?;
        detail_total = detail_total.checked_add(tokens)?;
        match detail.get("modality")?.as_str()? {
            "TEXT" => output_text_tokens = output_text_tokens.checked_add(tokens)?,
            "IMAGE" => output_image_tokens = output_image_tokens.checked_add(tokens)?,
            _ => return None,
        }
    }
    if detail_total != candidate_tokens {
        return None;
    }

    Some(
        (input_tokens as f64 * 0.5
            + (output_text_tokens.checked_add(thinking_tokens)? as f64 * 3.0)
            + output_image_tokens as f64 * 60.0)
            / 1_000_000.0,
    )
}

#[cfg(test)]
#[path = "images_tests.rs"]
mod tests;
