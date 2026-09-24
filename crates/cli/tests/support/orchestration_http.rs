use rushdino_common::AppConfig;
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::Value;
use std::{io, path::Path};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    process::Command,
};

pub const SECRET: &str = "fixture-only-work-secret";

pub struct CapturedRequest {
    pub line: String,
    pub authorization: String,
    pub body: Vec<u8>,
}

pub fn write_cli_config(home: &Path, port: u16) {
    let mut config = AppConfig::default();
    config.host = "127.0.0.1".into();
    config.port = port;
    config.security.hmac_auth_enabled = true;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.save_to_path(&home.join("config.toml")).unwrap();
    std::fs::write(
        home.join("credentials.toml"),
        format!("api_secret = \"{}\"\n", SECRET),
    )
    .unwrap();
}

pub async fn run_cli(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rushdino"))
        .args(args)
        .env_clear()
        .env("RUSHDINO_HOME", home)
        .env("HOME", home)
        .output()
        .await
        .unwrap()
}

pub async fn read_request(stream: &mut TcpStream) -> io::Result<CapturedRequest> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 4096];
    let (header_end, content_length) = loop {
        let count = stream.read(&mut chunk).await?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "request closed",
            ));
        }
        bytes.extend_from_slice(&chunk[..count]);
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            let header_end = end + 4;
            let headers = String::from_utf8_lossy(&bytes[..header_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            while bytes.len() < header_end + content_length {
                let count = stream.read(&mut chunk).await?;
                if count == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "request body closed",
                    ));
                }
                bytes.extend_from_slice(&chunk[..count]);
            }
            break (header_end, content_length);
        }
    };
    let headers = String::from_utf8_lossy(&bytes[..header_end]);
    let line = headers.lines().next().unwrap_or_default().to_owned();
    let authorization = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim().to_owned())
        })
        .unwrap_or_default();
    Ok(CapturedRequest {
        line,
        authorization,
        body: bytes[header_end..header_end + content_length].to_vec(),
    })
}

pub async fn write_json(stream: &mut TcpStream, value: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(value).unwrap();
    let response = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.shutdown().await
}

pub fn signature_is_valid(authorization: &str, method: &str, path: &str, body: &[u8]) -> bool {
    let Some((scheme, rest)) = authorization.split_once(' ') else {
        return false;
    };
    if scheme != "HMAC-SHA256" {
        return false;
    }
    let mut components = rest.split('.');
    let (Some(timestamp), Some(nonce), Some(signature)) =
        (components.next(), components.next(), components.next())
    else {
        return false;
    };
    if components.next().is_some() {
        return false;
    }
    let Ok(timestamp) = timestamp.parse::<u64>() else {
        return false;
    };
    let key = hex::decode(SECRET).unwrap_or_else(|_| SECRET.as_bytes().to_vec());
    let expected = compute_hmac(
        &key,
        &canonical_message(timestamp, nonce, method, path, body),
    );
    signature == expected
}
