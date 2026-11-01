//! Sequenced stdin for session executions.
use std::{
    io::Write,
    process::ChildStdin,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread,
};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{Phase, Session, State, Supervisor};

const INPUT_QUEUE_MAX: u64 = 128 * 1024;
const INPUT_MAX: usize = 64 * 1024;
const SESSION_INPUTS_MAX: usize = 4096;

impl Supervisor {
    /// Applies one sequenced input. A repeated sequence with the same digest
    /// is acknowledged without writing again; a gap, a changed digest or a
    /// closed session is refused, and a full queue answers at once.
    pub(super) fn input(self: &Arc<Self>, state: &mut State, message: &Value) -> Value {
        let id = message["execution"].as_str().unwrap_or_default().to_owned();
        let (Some(seq), Some(digest)) = (message["seq"].as_u64(), message["sha256"].as_str())
        else {
            return json!({"error": "invalid"});
        };
        let Some(bytes) = message["data"].as_str().and_then(|d| hex::decode(d).ok()) else {
            return json!({"error": "invalid"});
        };
        if seq == 0 || bytes.len() > INPUT_MAX || hex::encode(Sha256::digest(&bytes)) != digest {
            return json!({"error": "invalid"});
        }
        let close = message["close"] == true;
        let Some(execution) = state.executions.get(&id) else {
            return json!({"error": "unknown-execution"});
        };
        let Some(session) = execution.session.as_ref() else {
            return json!({"error": "not-session"});
        };
        let next = session.digests.len() as u64 + 1;
        if seq < next {
            return if session.digests[(seq - 1) as usize] == digest {
                json!({"seq": seq, "duplicate": true, "session": session.status()})
            } else {
                json!({"error": "conflict"})
            };
        }
        if seq > next {
            return json!({"error": "sequence-gap", "expected": next});
        }
        if execution.phase != Phase::Running || session.closed {
            let reason = if session.closed && execution.phase == Phase::Running {
                "input_closed".to_owned()
            } else {
                execution
                    .stop_reason
                    .clone()
                    .unwrap_or_else(|| execution.phase.label().to_owned())
            };
            return json!({"error": "closed", "reason": reason});
        }
        let pending = session.pending.load(Ordering::SeqCst);
        if session.digests.len() >= SESSION_INPUTS_MAX
            || pending + bytes.len() as u64 > INPUT_QUEUE_MAX
        {
            return json!({"error": "saturated", "pendingBytes": pending});
        }
        let recorded = json!({"execution": id, "inputSeq": seq, "sha256": digest, "bytes": bytes.len(), "close": close});
        if !self.record(state, "input", recorded) {
            return json!({"error": "journal_unavailable"});
        }
        let Some(session) = state
            .executions
            .get_mut(&id)
            .and_then(|e| e.session.as_mut())
        else {
            return json!({"error": "closed", "reason": "journal_failure"});
        };
        let size = bytes.len() as u64;
        if let (false, Some(queue)) = (bytes.is_empty(), session.queue.as_ref()) {
            session.pending.fetch_add(size, Ordering::SeqCst);
            if queue.send(bytes).is_err() {
                session.pending.fetch_sub(size, Ordering::SeqCst);
            }
        }
        session.digests.push(digest.to_owned());
        session.bytes += size;
        if close {
            session.close();
        }
        json!({"seq": seq, "duplicate": false, "session": session.status()})
    }
}

/// Writes queued input to the session's stdin in order; stdin closes when
/// the queue does. A broken pipe drops later input.
pub(super) fn writer(mut stdin: ChildStdin) -> Session {
    let (queue, inputs) = mpsc::channel::<Vec<u8>>();
    let pending = Arc::new(AtomicU64::new(0));
    let counter = pending.clone();
    thread::spawn(move || {
        let mut broken = false;
        for chunk in inputs {
            broken = broken || stdin.write_all(&chunk).is_err();
            counter.fetch_sub(chunk.len() as u64, Ordering::SeqCst);
        }
    });
    Session {
        queue: Some(queue),
        pending,
        digests: Vec::new(),
        bytes: 0,
        closed: false,
    }
}
