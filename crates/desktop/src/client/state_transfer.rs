//! Moving a server's whole state to another server through this desktop: the source packs an
//! encrypted bundle, the desktop carries it to the target in signed pieces, the target applies it
//! and restarts. The one-time key lives only in this process's memory, and the bundle on this
//! computer only while it is carried.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rand::RngCore as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::api::{ApiClient, ApiError};
use crate::models::CliProviderStatus;

/// How long a source may take to stop its outside work and answer an export.
const EXPORT_START_TIMEOUT: Duration = Duration::from_secs(120);
/// How long the bundle may take to come down from the source.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
/// How long the target may take to restart and apply the bundle (migrations included).
const APPLY_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// Status checks on one server that may fail in a row before the move gives up.
const POLL_FAILURES: u32 = 10;
/// Tries for one piece of the bundle before the move gives up.
const PIECE_TRIES: u32 = 5;
const MAX_CHUNK: usize = 1024 * 1024;
/// The bundle's name in its upload; the target keeps it in no folder bots can reach.
const BUNDLE_NAME: &str = "state.rdstate";

/// What to do with a linked Space: a folder outside the source's RushDino home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkedMode {
    /// Clone the repository again from its remote.
    Clone,
    /// Carry the folder's files in the bundle.
    Copy,
    /// Leave the folder out.
    Leave,
}

/// A linked Space on the source (`GET /api/state/linked-spaces`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedSpace {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub exists: bool,
    #[serde(default)]
    pub remote: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    /// Changes a clone would not carry.
    #[serde(default)]
    pub dirty: bool,
    #[serde(default)]
    pub files: u64,
    #[serde(default)]
    pub bytes: u64,
    pub suggested: LinkedMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HandOverState {
    /// The work stopped for a move that has not finished.
    Paused,
    /// Another server took the state and the work.
    Moved,
}

/// A server whose outside work (Telegram, routines, Dreaming) is stopped for a move.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandOver {
    pub state: HandOverState,
    #[serde(default)]
    pub since: String,
    /// The server that took the work, once it did.
    #[serde(default)]
    pub target: Option<String>,
}

/// What a bundle holds, as its manifest says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Manifest {
    pub app_version: String,
    pub schema_version: i64,
    pub server_name: String,
    pub secrets: bool,
    pub traces: bool,
    pub hand_over: bool,
    pub files: u64,
    pub file_bytes: u64,
    pub database_bytes: u64,
    /// Rows of the main kinds of data: `bots`, `conversations`, `memory`, `spaces`…
    pub counts: BTreeMap<String, i64>,
}

/// What the last import or undo on a server did.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastResult {
    pub ok: bool,
    pub at: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub manifest: Option<Manifest>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub error: Option<String>,
}

/// `GET /api/state`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferStatus {
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub hand_over: Option<HandOver>,
    #[serde(default)]
    pub last_result: Option<LastResult>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum JobStatus {
    Running,
    Ready,
    Staged,
    Failed,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    id: String,
    status: JobStatus,
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default)]
    error: Option<String>,
}

/// The parts of `/healthz` a move checks before it starts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TransferHealth {
    pub version: Option<String>,
    pub schema_version: Option<i64>,
    pub state_format: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveOptions {
    /// Carry API keys, bot tokens and connector sign-ins.
    pub secrets: bool,
    /// Carry traces and logs.
    pub traces: bool,
    /// The source stops its outside work and the target runs it ("Hand over"); otherwise the
    /// source keeps running and the target starts with Telegram and routines off.
    pub hand_over: bool,
    /// What to do with each linked Space, by id.
    pub linked: BTreeMap<String, LinkedMode>,
    /// The target adds what it lacks and keeps all it has, rather than taking the source's
    /// data in place of its own.
    pub merge: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Checking,
    Packing,
    Downloading,
    Sending,
    Applying,
    HandingOver,
}

impl Step {
    pub const ALL: [Step; 6] = [
        Step::Checking,
        Step::Packing,
        Step::Downloading,
        Step::Sending,
        Step::Applying,
        Step::HandingOver,
    ];
}

/// Where a move is: its step, and bytes done of `total` while the bundle is carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub step: Step,
    pub done: u64,
    pub total: u64,
}

impl Progress {
    fn at(step: Step) -> Self {
        Self {
            step,
            done: 0,
            total: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveReport {
    pub manifest: Manifest,
    /// The bundle's size.
    pub bytes: u64,
    /// What the target said about the import, and anything the move could not finish.
    pub notes: Vec<String>,
    /// What the operator still does, such as signing coding agent CLIs in on the target.
    pub next_steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveFailure {
    pub message: String,
    /// For a hand-over: whether the source runs its paused work again.
    pub resumed: Option<bool>,
}

impl MoveFailure {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            resumed: None,
        }
    }
}

impl From<ApiError> for MoveFailure {
    fn from(error: ApiError) -> Self {
        Self::new(error.message)
    }
}

/// A fresh one-time bundle key: 32 random bytes in base64.
pub fn new_key() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    STANDARD.encode(bytes)
}

/// Whether `target` can take a bundle from `source`: both pack state the same way, and the
/// target knows every migration the source ran.
pub fn check_versions(
    source: &TransferHealth,
    target: &TransferHealth,
    source_name: &str,
    target_name: &str,
) -> Result<(), String> {
    let (Some(source_format), Some(target_format)) = (source.state_format, target.state_format)
    else {
        let old = if source.state_format.is_none() {
            source_name
        } else {
            target_name
        };
        return Err(format!(
            "{old} runs a RushDino that can't move data. Update it, then try again."
        ));
    };
    if source_format != target_format {
        return Err(format!(
            "{source_name} and {target_name} pack data differently. Update both to the same \
             RushDino, then try again."
        ));
    }
    let source_schema = source.schema_version.unwrap_or_default();
    let target_schema = target.schema_version.unwrap_or_default();
    if target_schema < source_schema {
        let versions = match (source.version.as_deref(), target.version.as_deref()) {
            (Some(s), Some(t)) => format!(" (v{t}, {source_name} runs v{s})"),
            _ => String::new(),
        };
        return Err(format!(
            "{target_name} runs an older RushDino than {source_name}{versions}. Update \
             {target_name}, then try again."
        ));
    }
    Ok(())
}

/// Coding agent CLIs signed in on the source but not ready on the target: their sign-ins
/// never move with the data.
pub fn next_steps(
    source: &[CliProviderStatus],
    target: &[CliProviderStatus],
    target_name: &str,
) -> Vec<String> {
    let mut install = Vec::new();
    let mut sign_in = Vec::new();
    for cli in source.iter().filter(|cli| cli.auth_state == "ready") {
        match target.iter().find(|other| other.id == cli.id) {
            Some(other) if other.auth_state == "ready" => {}
            Some(other) if other.installed => sign_in.push(cli.binary.clone()),
            _ => install.push(cli.binary.clone()),
        }
    }
    let mut steps = Vec::new();
    if !install.is_empty() {
        steps.push(format!(
            "Install and sign in {} on {target_name} (Settings › Providers).",
            join_names(&install)
        ));
    }
    if !sign_in.is_empty() {
        steps.push(format!(
            "Sign in {} on {target_name} (Settings › Providers).",
            join_names(&sign_in)
        ));
    }
    steps
}

/// "codex", "codex and claude", "codex, claude and agy".
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Where the bundle waits on this computer while it is carried.
fn bundle_path(job_id: &str) -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join("RushDino").join("state-transfer");
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let name: String = job_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    Ok(dir.join(format!("{name}.rdstate")))
}

/// Removes the carried bundle however the move ends.
struct Carried(PathBuf);

impl Drop for Carried {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl ApiClient {
    /// Whether an import waits for a restart, a hand-over, and what the last import did.
    pub async fn transfer_status(&self) -> Result<TransferStatus, ApiError> {
        self.get("/api/state").await
    }

    /// The linked Spaces a move would clone, copy or leave out.
    pub async fn linked_spaces(&self) -> Result<Vec<LinkedSpace>, ApiError> {
        #[derive(Deserialize)]
        struct Listed {
            spaces: Vec<LinkedSpace>,
        }
        Ok(self.get::<Listed>("/api/state/linked-spaces").await?.spaces)
    }

    /// Runs the work a hand-over stopped on this server again.
    pub async fn resume_hand_over(&self) -> Result<(), ApiError> {
        self.post_json::<Value>("/api/state/hand-over", Some(&json!({ "action": "resume" })))
            .await
            .map(drop)
    }

    async fn transfer_health(&self) -> Result<TransferHealth, ApiError> {
        self.get("/healthz").await
    }
}

/// Moves `source`'s state onto `target`, replacing the target's data or merging into it (the
/// target backs its data up first either way). Calls `progress` as it goes.
pub async fn move_state(
    source: &ApiClient,
    target: &ApiClient,
    source_name: &str,
    target_name: &str,
    options: MoveOptions,
    progress: &(dyn Fn(Progress) + Send + Sync),
) -> Result<MoveReport, MoveFailure> {
    progress(Progress::at(Step::Checking));
    let (source_health, target_health) =
        tokio::join!(source.transfer_health(), target.transfer_health());
    let (source_health, target_health) = (
        source_health.map_err(|e| unreachable_server(source_name, e))?,
        target_health.map_err(|e| unreachable_server(target_name, e))?,
    );
    check_versions(&source_health, &target_health, source_name, target_name)
        .map_err(MoveFailure::new)?;
    let target_status = target.transfer_status().await?;
    if target_status.pending {
        return Err(MoveFailure::new(format!(
            "{target_name} has data waiting to be applied at its next start. Restart \
             {target_name}, then try again."
        )));
    }
    let applied_before = target_status.last_result.map(|result| result.at);

    progress(Progress::at(Step::Packing));
    let key = new_key();
    let body = json!({
        "key": key,
        "secrets": options.secrets,
        "traces": options.traces,
        "handOver": options.hand_over,
        "linkedSpaces": options.linked,
    });
    let export: Job = source
        .post_json_waiting("/api/state/exports", &body, EXPORT_START_TIMEOUT)
        .await?;
    let export_route = format!("/api/state/exports/{}", ApiClient::path_segment(&export.id));

    let import = json!({
        "key": key,
        "mode": if options.merge { "merge" } else { "replace" },
    });
    let carried = carry(
        source,
        target,
        &export,
        &import,
        applied_before.as_deref(),
        target_name,
        progress,
    )
    .await;
    let _ = source
        .send_json::<Value>(reqwest::Method::DELETE, &export_route, None)
        .await;
    let (applied, bytes) = match carried {
        Ok(done) => done,
        Err(mut failure) => {
            if options.hand_over {
                failure.resumed = Some(source.resume_hand_over().await.is_ok());
            }
            return Err(failure);
        }
    };

    let mut notes = applied.notes;
    if options.hand_over {
        progress(Progress::at(Step::HandingOver));
        let finished = source
            .post_json::<Value>(
                "/api/state/hand-over",
                Some(&json!({ "action": "complete", "target": target_name })),
            )
            .await;
        if let Err(error) = finished {
            notes.push(format!(
                "{source_name} kept its OpenAI and Anthropic sign-ins ({}). Sign out there so \
                 the two servers don't sign each other out.",
                error.message
            ));
        }
    }

    let (source_clis, target_clis) =
        tokio::join!(source.get_cli_providers(), target.get_cli_providers());
    let next_steps = match (source_clis, target_clis) {
        (Ok(source_clis), Ok(target_clis)) => next_steps(&source_clis, &target_clis, target_name),
        _ => Vec::new(),
    };
    Ok(MoveReport {
        manifest: applied.manifest.unwrap_or_default(),
        bytes,
        notes,
        next_steps,
    })
}

fn unreachable_server(name: &str, error: ApiError) -> MoveFailure {
    MoveFailure::new(format!("Can't reach {name}: {}", error.message))
}

/// Waits for the export, carries it to the target and waits until the target applied it.
/// `import` is the import's request without its upload.
async fn carry(
    source: &ApiClient,
    target: &ApiClient,
    export: &Job,
    import: &Value,
    applied_before: Option<&str>,
    target_name: &str,
    progress: &(dyn Fn(Progress) + Send + Sync),
) -> Result<(LastResult, u64), MoveFailure> {
    let export_route = format!("/api/state/exports/{}", ApiClient::path_segment(&export.id));
    let total = wait_for_job(source, &export_route, JobStatus::Ready)
        .await?
        .and_then(|job| job.bytes)
        .unwrap_or_default();

    let path = bundle_path(&export.id).map_err(|e| MoveFailure::new(e.to_string()))?;
    let _ = std::fs::remove_file(&path);
    let carried = Carried(path);
    progress(Progress {
        step: Step::Downloading,
        done: 0,
        total,
    });
    let on_download = |done: u64| {
        progress(Progress {
            step: Step::Downloading,
            done,
            total,
        })
    };
    let size = source
        .download_to_file(
            &format!("{export_route}/download"),
            &carried.0,
            DOWNLOAD_TIMEOUT,
            &on_download,
        )
        .await?;
    if total > 0 && size != total {
        return Err(MoveFailure::new(
            "The download ended early. Try again.".to_owned(),
        ));
    }

    let upload_id = send_bundle(target, &carried.0, size, progress).await?;
    drop(carried);

    progress(Progress::at(Step::Applying));
    let mut body = import.clone();
    body["uploadId"] = json!(upload_id);
    let started: Result<Job, ApiError> = target.post_json("/api/state/imports", Some(&body)).await;
    let import = match started {
        Ok(import) => import,
        Err(error) => {
            let _ = target
                .send_json::<Value>(
                    reqwest::Method::DELETE,
                    &format!("/api/uploads/{}", ApiClient::path_segment(&upload_id)),
                    None,
                )
                .await;
            return Err(error.into());
        }
    };
    let import_route = format!("/api/state/imports/{}", ApiClient::path_segment(&import.id));
    // The target restarts soon after it staged the bundle; once it stops answering for the job,
    // its status tells how the import went.
    wait_for_job(target, &import_route, JobStatus::Staged).await?;
    let applied = wait_for_apply(target, &import_route, applied_before, target_name).await?;
    Ok((applied, size))
}

/// Polls a job until it reaches `done`. An import's job ends with its server, which restarts
/// once it staged the bundle: then this returns `None`, and the server's status says the rest.
async fn wait_for_job(
    api: &ApiClient,
    route: &str,
    done: JobStatus,
) -> Result<Option<Job>, MoveFailure> {
    let mut failures = 0;
    loop {
        match api.get::<Job>(route).await {
            Ok(job) if job.status == done => return Ok(Some(job)),
            Ok(job) if job.status == JobStatus::Failed => {
                return Err(MoveFailure::new(
                    job.error
                        .unwrap_or_else(|| "The server could not finish it.".to_owned()),
                ));
            }
            Ok(_) => failures = 0,
            Err(error) => {
                let gone = error.status_code == Some(404) || error.status_code.is_none();
                if done == JobStatus::Staged && gone {
                    return Ok(None);
                }
                failures += 1;
                if failures >= POLL_FAILURES {
                    return Err(error.into());
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Waits until the target restarted and recorded an import newer than `applied_before`.
async fn wait_for_apply(
    target: &ApiClient,
    import_route: &str,
    applied_before: Option<&str>,
    target_name: &str,
) -> Result<LastResult, MoveFailure> {
    let started = Instant::now();
    loop {
        if let Ok(status) = target.transfer_status().await
            && !status.pending
            && let Some(result) = status.last_result
            && Some(result.at.as_str()) != applied_before
        {
            if result.ok {
                return Ok(result);
            }
            return Err(MoveFailure::new(format!(
                "{target_name} could not apply the data and kept its own: {}",
                result.error.unwrap_or_else(|| "no reason given".to_owned())
            )));
        }
        // A check that failed while the import ran: the server did not restart, and its job
        // says why.
        if let Ok(job) = target.get::<Job>(import_route).await
            && job.status == JobStatus::Failed
        {
            return Err(MoveFailure::new(job.error.unwrap_or_else(|| {
                format!("{target_name} could not take the data.")
            })));
        }
        if started.elapsed() > APPLY_TIMEOUT {
            return Err(MoveFailure::new(format!(
                "{target_name} did not come back within {} minutes. Check it with `rushdino \
                 state status` there.",
                APPLY_TIMEOUT.as_secs() / 60
            )));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Sends the bundle at `path` to `target` as a state-import upload and returns the upload's id.
/// A piece that fails is tried again; the server takes a piece it already has as done.
async fn send_bundle(
    target: &ApiClient,
    path: &Path,
    size: u64,
    progress: &(dyn Fn(Progress) + Send + Sync),
) -> Result<String, MoveFailure> {
    use tokio::io::AsyncReadExt as _;

    let started: Value = target
        .post_json(
            "/api/uploads",
            Some(&json!({
                "files": [{ "path": BUNDLE_NAME, "size": size }],
                "stateImport": true,
            })),
        )
        .await?;
    let id = started["id"]
        .as_str()
        .ok_or_else(|| MoveFailure::new("The target did not start the upload."))?
        .to_owned();
    let chunk = started["chunkBytes"]
        .as_u64()
        .map_or(MAX_CHUNK, |n| (n as usize).clamp(16 * 1024, MAX_CHUNK));
    let id_segment = ApiClient::path_segment(&id);
    let local = |e: std::io::Error| MoveFailure::new(format!("{}: {e}", path.display()));

    let sent = async {
        let mut file = tokio::fs::File::open(path).await.map_err(local)?;
        let mut buffer = vec![0u8; chunk];
        let mut offset = 0u64;
        progress(Progress {
            step: Step::Sending,
            done: 0,
            total: size,
        });
        while offset < size {
            let mut filled = 0;
            while filled < chunk {
                let n = file.read(&mut buffer[filled..]).await.map_err(local)?;
                if n == 0 {
                    break;
                }
                filled += n;
            }
            if filled == 0 {
                return Err(MoveFailure::new("The bundle on this computer ended early."));
            }
            let route = format!("/api/uploads/{id_segment}/files/0/{offset}");
            let mut tries = 0;
            loop {
                match target.put_bytes(&route, buffer[..filled].to_vec()).await {
                    Ok(_) => break,
                    Err(error) => {
                        tries += 1;
                        let transient = error.retryable
                            || error.status_code.is_none()
                            || error.status_code.is_some_and(|code| code >= 500);
                        if !transient || tries >= PIECE_TRIES {
                            return Err(MoveFailure::from(error));
                        }
                        tokio::time::sleep(Duration::from_secs(1 << tries.min(4))).await;
                    }
                }
            }
            offset += filled as u64;
            progress(Progress {
                step: Step::Sending,
                done: offset,
                total: size,
            });
        }
        Ok(())
    }
    .await;
    if let Err(failure) = sent {
        let _ = target
            .send_json::<Value>(
                reqwest::Method::DELETE,
                &format!("/api/uploads/{id_segment}"),
                None,
            )
            .await;
        return Err(failure);
    }
    Ok(id)
}

#[cfg(test)]
#[path = "state_transfer_tests.rs"]
mod tests;
