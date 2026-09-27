//! The Supervisor's bounded, hash-chained journal. Each line is
//! `{"r":<body>,"mac":"<hex>"}`; the MAC covers the exact body text, which
//! carries its sequence number and the previous MAC.
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
};

use rushdino_supervisor::protocol::mac;
use serde_json::{json, Map, Value};

pub const MAX_BYTES: u64 = 4 * 1024 * 1024;

pub struct Journal {
    path: PathBuf,
    key: Vec<u8>,
    last: String,
    seq: u64,
}

pub struct Loaded {
    pub journal: Journal,
    pub records: Vec<Value>,
    /// The first line that failed verification, if any.
    pub fault: Option<String>,
}

impl Journal {
    pub fn load(path: PathBuf, key: Vec<u8>) -> Loaded {
        let mut journal = Journal {
            path,
            key,
            last: String::new(),
            seq: 0,
        };
        let mut records = Vec::new();
        let mut fault = None;
        let data = fs::read_to_string(&journal.path).unwrap_or_default();
        for (index, line) in data.lines().enumerate() {
            match journal.verify(line) {
                Some((body, tag)) => {
                    journal.last = tag;
                    journal.seq += 1;
                    records.push(body);
                }
                None => {
                    fault = Some(format!("line {} fails verification", index + 1));
                    break;
                }
            }
        }
        Loaded {
            journal,
            records,
            fault,
        }
    }

    fn verify(&self, line: &str) -> Option<(Value, String)> {
        let rest = line.strip_prefix("{\"r\":")?;
        let (text, tail) = rest.rsplit_once(",\"mac\":\"")?;
        let tag = tail.strip_suffix("\"}")?;
        if mac(&self.key, text.as_bytes()) != tag {
            return None;
        }
        let body: Value = serde_json::from_str(text).ok()?;
        let chained = body["seq"].as_u64() == Some(self.seq + 1) && body["prev"] == self.last;
        chained.then(|| (body, tag.to_owned()))
    }

    pub fn append(&mut self, kind: &str, mut body: Map<String, Value>) -> Result<Value, String> {
        body.insert("kind".into(), json!(kind));
        body.insert("seq".into(), json!(self.seq + 1));
        body.insert("prev".into(), json!(self.last));
        body.insert("atMs".into(), json!(now_ms()));
        let text = Value::Object(body).to_string();
        let tag = mac(&self.key, text.as_bytes());
        let line = format!("{{\"r\":{text},\"mac\":\"{tag}\"}}\n");
        let size = fs::metadata(&self.path).map_or(0, |m| m.len());
        if size + line.len() as u64 > MAX_BYTES {
            return Err("journal bound reached".into());
        }
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.path)
            .map_err(|e| e.to_string())?;
        file.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        self.seq += 1;
        self.last = tag;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}
