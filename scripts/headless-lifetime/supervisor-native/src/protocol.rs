use hmac::{Hmac, Mac};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub const VERSION: i64 = 1;
pub const PROTOCOL: i64 = 1;
pub const MAX_FRAME: usize = 65536;
pub const MAX_JOURNAL_BYTES: u64 = 4 * 1024 * 1024;

pub fn canonical(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).expect("json")
}

pub fn mac(key: &[u8], value: &Value) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("key");
    m.update(&canonical(value));
    hex::encode(m.finalize().into_bytes())
}

pub fn seal(key: &[u8], mut body: Map<String, Value>) -> Value {
    body.insert("v".into(), Value::from(VERSION));
    let tag = mac(key, &Value::Object(body.clone()));
    body.insert("mac".into(), Value::from(tag));
    Value::Object(body)
}

pub fn verify(key: &[u8], message: &Value) -> bool {
    let Some(obj) = message.as_object() else {
        return false;
    };
    let Some(tag) = obj.get("mac").and_then(Value::as_str) else {
        return false;
    };
    let mut body = obj.clone();
    body.remove("mac");
    if body.get("v").and_then(Value::as_i64) != Some(VERSION) {
        return false;
    }
    let Ok(expected) = hex::decode(tag) else {
        return false;
    };
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("key");
    m.update(&canonical(&Value::Object(body)));
    m.verify_slice(&expected).is_ok()
}

#[derive(Debug)]
pub enum FrameError {
    Io(#[allow(dead_code)] std::io::Error),
    Oversized,
    Malformed,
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
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(FrameError::Malformed),
    }
}

pub fn send(stream: &mut impl Write, value: &Value) -> std::io::Result<()> {
    let data = canonical(value);
    if data.len() > MAX_FRAME {
        return Err(std::io::Error::other("oversized"));
    }
    let mut frame = (data.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(&data);
    stream.write_all(&frame)
}

pub fn sha256_file(path: &Path) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|bytes| hex::encode(Sha256::digest(bytes)))
}

#[derive(Debug)]
pub struct JournalError(pub String);

pub struct Journal {
    pub path: PathBuf,
    key: Vec<u8>,
    pub records: Vec<Value>,
    pub errors: Vec<Value>,
    last: String,
    seq: i64,
}

impl Journal {
    pub fn open(path: PathBuf, key: Vec<u8>) -> Journal {
        let mut journal = Journal {
            path,
            key,
            records: vec![],
            errors: vec![],
            last: String::new(),
            seq: 0,
        };
        journal.load();
        journal
    }

    fn load(&mut self) {
        let Ok(data) = fs::read(&self.path) else {
            return;
        };
        let lines: Vec<&[u8]> = data.split(|b| *b == b'\n').collect();
        let mut prev = String::new();
        for (index, line) in lines.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            let ok = serde_json::from_slice::<Value>(line)
                .ok()
                .and_then(|entry| {
                    let body = entry.get("r")?;
                    let tag = entry.get("mac")?.as_str()?;
                    let valid = tag == mac(&self.key, body)
                        && body.get("prev").and_then(Value::as_str) == Some(prev.as_str())
                        && body.get("seq").and_then(Value::as_i64)
                            == Some(self.records.len() as i64 + 1);
                    valid.then(|| entry.clone())
                });
            match ok {
                Some(entry) => {
                    prev = entry["mac"].as_str().unwrap_or_default().to_string();
                    self.records.push(entry);
                }
                None => {
                    let torn = index == lines.len() - 1 && !data.ends_with(b"\n");
                    self.errors.push(serde_json::json!({
                        "line": index + 1,
                        "reason": if torn { "torn-tail" } else { "unverifiable" }
                    }));
                    break;
                }
            }
        }
        if let Some(last) = self.records.last() {
            self.last = last["mac"].as_str().unwrap_or_default().to_string();
            self.seq = last["r"]["seq"].as_i64().unwrap_or(0);
        }
    }

    pub fn quarantine(&mut self, millis: u128) -> Result<String, JournalError> {
        let target = self
            .path
            .with_file_name(format!("journal.jsonl.corrupt-{millis}"));
        fs::rename(&self.path, &target).map_err(|e| JournalError(e.to_string()))?;
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&self.path)
            .map_err(|e| JournalError(e.to_string()))?;
        for entry in &self.records {
            let mut line = canonical(entry);
            line.push(b'\n');
            file.write_all(&line)
                .map_err(|e| JournalError(e.to_string()))?;
        }
        file.sync_all().map_err(|e| JournalError(e.to_string()))?;
        Ok(target.display().to_string())
    }

    pub fn append(
        &mut self,
        kind: &str,
        mut body: Map<String, Value>,
        wall: f64,
        continuous: f64,
    ) -> Result<Value, JournalError> {
        body.insert("kind".into(), Value::from(kind));
        body.insert("seq".into(), Value::from(self.seq + 1));
        body.insert("prev".into(), Value::from(self.last.clone()));
        body.insert("wall".into(), Value::from(wall));
        body.insert("continuous".into(), Value::from(continuous));
        let body = Value::Object(body);
        let tag = mac(&self.key, &body);
        let entry = serde_json::json!({"r": body, "mac": tag});
        let mut data = canonical(&entry);
        data.push(b'\n');
        let size = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if size + data.len() as u64 > MAX_JOURNAL_BYTES {
            return Err(JournalError("journal bound".into()));
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&self.path)
            .map_err(|e| JournalError(e.to_string()))?;
        file.seek(SeekFrom::End(0))
            .map_err(|e| JournalError(e.to_string()))?;
        let written = file.write(&data).map_err(|e| JournalError(e.to_string()))?;
        if written != data.len() {
            return Err(JournalError("short write".into()));
        }
        file.sync_all().map_err(|e| JournalError(e.to_string()))?;
        self.records.push(entry.clone());
        self.last = tag;
        self.seq += 1;
        Ok(entry["r"].clone())
    }
}
