use axum::{
    extract::State,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::{io::Write, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::Semaphore,
};

async fn execute(
    State(slot): State<Arc<Semaphore>>,
    Json(mut request): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    let _permit = slot
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    if request["source"]
        .as_str()
        .is_none_or(|source| source.len() > 64 * 1024)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    request["input"] = Value::Null;
    request["cpuMs"] = json!(1000);
    let mut worker =
        Command::new(std::env::current_exe().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let pid = worker.id();
    let mut stdin = worker
        .stdin
        .take()
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    let stdout = worker
        .stdout
        .take()
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    let operation = async {
        stdin.write_all(format!("{request}\n").as_bytes()).await?;
        let mut output = Vec::new();
        stdout.take(64 * 1024 + 1).read_to_end(&mut output).await?;
        if output.len() > 64 * 1024 {
            return Err(std::io::Error::other("output_limit"));
        }
        let status = worker.wait().await?;
        Ok::<_, std::io::Error>((status, output))
    };
    let result = match tokio::time::timeout(Duration::from_millis(1500), operation).await {
        Ok(Ok((status, output))) => {
            json!({"pid":pid,"reaped":true,"exitCode":status.code(),"output":String::from_utf8_lossy(&output)})
        }
        other => {
            worker
                .kill()
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            worker
                .wait()
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            json!({"pid":pid,"reaped":true,"error":if other.is_err() {"wall_deadline"} else {"worker_io"}})
        }
    };
    Ok(Json(result))
}

pub fn serve() -> Result<(), Box<dyn std::error::Error>> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            println!("{}", json!({"address":listener.local_addr()?.to_string()}));
            std::io::stdout().flush()?;
            let app = Router::new()
                .route("/health", get(|| async { "ok" }))
                .route("/execute", post(execute))
                .with_state(Arc::new(Semaphore::new(1)));
            axum::serve(listener, app).await?;
            Ok(())
        })
}
