//! Framed, task-keyed control messages. A frame is `{"b": <body text>,
//! "mac": <hex>}`; the MAC covers the exact body bytes, so no JSON
//! canonicalization is involved. Times are integers.
use std::io::{Read, Write};

#[cfg(unix)]
use std::{os::unix::net::UnixStream, path::Path, time::Duration};

use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;

pub const PROTOCOL: i64 = 1;
pub const MAX_FRAME: usize = 256 * 1024;

pub fn mac(key: &[u8], bytes: &[u8]) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("hmac accepts any key");
    m.update(bytes);
    hex::encode(m.finalize().into_bytes())
}

fn mac_matches(key: &[u8], bytes: &[u8], tag: &str) -> bool {
    let Ok(expected) = hex::decode(tag) else {
        return false;
    };
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("hmac accepts any key");
    m.update(bytes);
    m.verify_slice(&expected).is_ok()
}

pub fn seal(key: &[u8], body: Value) -> Value {
    let text = body.to_string();
    json!({"b": text, "mac": mac(key, text.as_bytes())})
}

/// The authenticated body of a frame; anything else in the frame fails.
pub fn open(key: &[u8], frame: &Value) -> Option<Value> {
    let object = frame.as_object()?;
    if object.len() != 2 {
        return None;
    }
    let text = object.get("b")?.as_str()?;
    let tag = object.get("mac")?.as_str()?;
    if !mac_matches(key, text.as_bytes(), tag) {
        return None;
    }
    serde_json::from_str::<Value>(text)
        .ok()
        .filter(Value::is_object)
}

#[derive(Debug)]
pub enum FrameError {
    Io(std::io::Error),
    Oversized,
    Malformed,
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Oversized => f.write_str("oversized frame"),
            Self::Malformed => f.write_str("malformed frame"),
        }
    }
}

pub fn recv(stream: &mut impl Read) -> Result<Value, FrameError> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).map_err(FrameError::Io)?;
    let size = u32::from_be_bytes(header) as usize;
    if size > MAX_FRAME {
        return Err(FrameError::Oversized);
    }
    let mut data = vec![0u8; size];
    stream.read_exact(&mut data).map_err(FrameError::Io)?;
    match serde_json::from_slice::<Value>(&data) {
        Ok(value @ Value::Object(_)) => Ok(value),
        _ => Err(FrameError::Malformed),
    }
}

pub fn send(stream: &mut impl Write, frame: &Value) -> std::io::Result<()> {
    let data = frame.to_string().into_bytes();
    if data.len() > MAX_FRAME {
        return Err(std::io::Error::other("oversized frame"));
    }
    let mut out = u32::try_from(data.len())
        .expect("bounded frame")
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(&data);
    stream.write_all(&out)
}

/// One sealed request and its verified reply. `fd`, if any, follows the
/// frame on the same connection.
#[cfg(unix)]
pub fn request(
    socket: &Path,
    key: &[u8],
    body: Value,
    timeout: Duration,
    fd: Option<std::os::fd::RawFd>,
) -> std::io::Result<Value> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    send(&mut stream, &seal(key, body))?;
    if let Some(fd) = fd {
        crate::channel::send_fd(&stream, fd)?;
    }
    let frame = recv(&mut stream).map_err(|error| match error {
        FrameError::Io(error) => error,
        other => std::io::Error::other(other.to_string()),
    })?;
    open(key, &frame).ok_or_else(|| std::io::Error::other("unauthenticated reply"))
}
