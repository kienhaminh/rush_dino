//! The server end of a domain's task channel. Every connection a domain
//! dials is bound to the task that launched the domain; requests enter the
//! same admission as HTTP and the agent tool, re-binding the task on each
//! call so revocation and grant changes apply. A script worker's first
//! connection instead becomes its host bridge.
use std::sync::Weak;
#[cfg(unix)]
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[cfg(windows)]
use std::os::windows::io::OwnedHandle as OwnedFd;
#[cfg(unix)]
use std::os::{fd::OwnedFd, unix::net::UnixStream};

#[cfg(unix)]
use rushdino_common::commands::{CommandError, CommandResult, ErrorCode};
#[cfg(unix)]
use rushdino_supervisor::channel::{self, REPLY_MAX, REQUEST_MAX};
#[cfg(unix)]
use serde_json::{json, Value};
#[cfg(unix)]
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[cfg(unix)]
use super::Caller;
use super::CommandService;

/// Commands a domain can never start: executions nest only through the
/// reasoning agent in version 1.
#[cfg(unix)]
const NESTED: [&str; 3] = ["exec.script", "exec.task", "execution.verify"];
/// Connections one domain may hold open; further dials are closed at once.
#[cfg(unix)]
const CONNECTIONS_MAX: usize = 8;
/// How long a new connection may take to send its request.
#[cfg(unix)]
const FIRST_FRAME: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone)]
pub(crate) struct Origin {
    pub task_id: String,
    pub execution_id: String,
    pub script: bool,
}

/// Opens a channel for one domain and serves it until every holder of the
/// returned domain end has closed it.
#[cfg(unix)]
pub(crate) fn open(host: Option<Weak<CommandService>>, origin: Origin) -> std::io::Result<OwnedFd> {
    let (server_end, domain_end) = UnixStream::pair()?;
    let runtime = tokio::runtime::Handle::current();
    std::thread::Builder::new()
        .name("task-channel".into())
        .spawn(move || {
            let open = Arc::new(AtomicUsize::new(0));
            while let Ok(Some((connection, sent))) = channel::accept(&server_end) {
                if open.fetch_add(1, Ordering::SeqCst) >= CONNECTIONS_MAX {
                    open.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let (host, origin, open) = (host.clone(), origin.clone(), open.clone());
                runtime.spawn(async move {
                    if let Err(error) = serve(host, origin, connection, sent).await {
                        tracing::debug!(%error, "task channel connection ended");
                    }
                    open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        })?;
    Ok(OwnedFd::from(domain_end))
}

#[cfg(unix)]
async fn serve(
    host: Option<Weak<CommandService>>,
    origin: Origin,
    connection: UnixStream,
    sent: UnixStream,
) -> std::io::Result<()> {
    connection.set_nonblocking(true)?;
    let mut stream = tokio::net::UnixStream::from_std(connection)?;
    let first = tokio::time::timeout(FIRST_FRAME, read_frame(&mut stream, REQUEST_MAX)).await;
    drop(sent);
    let Ok(first) = first else {
        return Ok(());
    };
    let Some(first) = first? else {
        return Ok(());
    };
    let Some(service) = host.and_then(|h| h.upgrade()) else {
        let refused = unavailable(&first);
        return write_frame(&mut stream, &refused).await;
    };
    if first["kind"] == "script" {
        if !origin.script {
            return Ok(());
        }
        return super::script::host(service, origin, stream).await;
    }
    let result = service.invoke_in_domain(&origin.task_id, first).await;
    write_frame(
        &mut stream,
        &serde_json::to_value(result).unwrap_or_default(),
    )
    .await
}

#[cfg(unix)]
fn unavailable(request: &Value) -> Value {
    serde_json::to_value(CommandResult::failed(
        request["commandId"].as_str().map(str::to_owned),
        None,
        request["requestId"].as_str().map(str::to_owned),
        CommandError::new(
            ErrorCode::TransportUnavailable,
            "the runtime is not serving this task channel",
        ),
    ))
    .unwrap_or_default()
}

#[cfg(windows)]
pub(crate) fn open(
    _host: Option<Weak<CommandService>>,
    _origin: Origin,
) -> std::io::Result<OwnedFd> {
    let _ = (_origin.task_id, _origin.execution_id, _origin.script);
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "confined task IPC is unavailable on Windows",
    ))
}

#[cfg(unix)]
impl CommandService {
    /// Admits one request from inside a domain of `task_id`.
    pub(crate) async fn invoke_in_domain(&self, task_id: &str, request: Value) -> CommandResult {
        let command = request["commandId"].as_str().map(str::to_owned);
        let fail = |error: CommandError| {
            CommandResult::failed(
                command.clone(),
                request["contractVersion"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok()),
                request["requestId"].as_str().map(str::to_owned),
                error,
            )
        };
        if command.as_deref().is_some_and(|c| NESTED.contains(&c)) {
            return fail(
                CommandError::new(
                    ErrorCode::CapabilityDenied,
                    "a script or process cannot start another script or task, or verify its task",
                )
                .with_details(json!({"reason": "nested_execution"})),
            );
        }
        match self.tasks.for_domain(task_id).await {
            Ok(binding) => self.invoke(&Caller::Task(binding), request).await,
            Err(error) => fail(error),
        }
    }
}

#[cfg(unix)]
pub(crate) async fn read_frame(
    stream: &mut (impl AsyncReadExt + Unpin),
    max: usize,
) -> std::io::Result<Option<Value>> {
    let mut header = [0u8; 4];
    match stream.read_exact(&mut header).await {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let size = u32::from_be_bytes(header) as usize;
    if size > max {
        return Err(std::io::Error::other("oversized frame"));
    }
    let mut data = vec![0u8; size];
    stream.read_exact(&mut data).await?;
    serde_json::from_slice::<Value>(&data)
        .ok()
        .filter(Value::is_object)
        .map(Some)
        .ok_or_else(|| std::io::Error::other("malformed frame"))
}

#[cfg(unix)]
pub(crate) async fn write_frame(
    stream: &mut (impl AsyncWriteExt + Unpin),
    frame: &Value,
) -> std::io::Result<()> {
    let data = frame.to_string().into_bytes();
    if data.len() > REPLY_MAX {
        return Err(std::io::Error::other("oversized frame"));
    }
    let mut out = u32::try_from(data.len())
        .expect("bounded frame")
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(&data);
    stream.write_all(&out).await
}
