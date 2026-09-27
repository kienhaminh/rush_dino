//! `script POLICY CWD STATUS_FD CHANNEL`: a fresh QuickJS worker in its own
//! domain. It enters the policy like the trampoline, then evaluates one
//! script whose only host API is the task channel at fd 3: `rd.call`,
//! `rd.emit` and a frozen context.
use std::{
    cell::Cell,
    io::Write,
    os::unix::net::UnixStream,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use rquickjs::{Context, Function, Object, Persistent, Runtime};
use rushdino_supervisor::channel::{self, CHANNEL_FD, REPLY_MAX};
use serde_json::{json, Value};

const STACK: usize = 512 * 1024;
const CPU_MAX_MS: u64 = 10_000;
const MEMORY_MAX: usize = 64 * 1024 * 1024;
const SOURCE_MAX: usize = 64 * 1024;

const RETURNED: i32 = 0;
const THREW: i32 = 3;
const LIMIT: i32 = 4;
const STALLED: i32 = 5;
const PROTOCOL: i32 = 6;

pub fn run(args: &[String]) -> i32 {
    let (Some(policy), Some(cwd), Some(fd), Some(channel)) =
        (args.first(), args.get(1), args.get(2), args.get(3))
    else {
        return 2;
    };
    let (Ok(status_fd), Ok(channel)) = (fd.parse::<i32>(), channel.parse::<i32>()) else {
        return 2;
    };
    let status_fd = match crate::serve::enter(policy, cwd, status_fd, Some(channel)) {
        Ok(fd) => fd,
        Err(code) => return code,
    };
    // SAFETY: closing the status descriptor reports a successful entry.
    unsafe { libc::close(status_fd) };
    let Ok(stream) = channel::dial(CHANNEL_FD) else {
        return PROTOCOL;
    };
    match evaluate(&stream) {
        Ok(code) => code,
        Err(error) => {
            let reason = if CPU_SPENT.load(Ordering::SeqCst) {
                "cpu"
            } else {
                "memory"
            };
            let _ = send(
                &stream,
                &json!({"kind": "complete", "completion": "limit", "reason": reason,
                    "error": {"name": "InternalError", "message": error}})
                .to_string(),
            );
            LIMIT
        }
    }
}

/// Set once the interrupt handler ends the script for its CPU allowance;
/// an uncatchable interrupt can surface as an engine error.
static CPU_SPENT: AtomicBool = AtomicBool::new(false);

fn send(stream: &UnixStream, text: &str) -> std::io::Result<()> {
    let mut frame = u32::try_from(text.len())
        .map_err(std::io::Error::other)?
        .to_be_bytes()
        .to_vec();
    frame.extend_from_slice(text.as_bytes());
    (&*stream).write_all(&frame)
}

fn read(stream: &UnixStream) -> Option<Value> {
    channel::read_frame(&mut &*stream, REPLY_MAX).ok().flatten()
}

/// Runs the script to its completion frame. An engine failure outside the
/// script, such as exhausted memory in the bridge itself, is an error.
fn evaluate(stream: &UnixStream) -> Result<i32, String> {
    if send(stream, &json!({"kind": "script"}).to_string()).is_err() {
        return Ok(PROTOCOL);
    }
    let Some(start) = read(stream).filter(|s| s["kind"] == "start") else {
        return Ok(PROTOCOL);
    };
    if start["source"]
        .as_str()
        .is_none_or(|s| s.len() > SOURCE_MAX)
    {
        return Ok(PROTOCOL);
    }
    let limits = &start["limits"];
    let cpu = Duration::from_millis(
        limits["cpuMs"]
            .as_u64()
            .unwrap_or(CPU_MAX_MS)
            .min(CPU_MAX_MS),
    );
    let memory = limits["memoryBytes"]
        .as_u64()
        .and_then(|m| usize::try_from(m).ok())
        .unwrap_or(MEMORY_MAX)
        .min(MEMORY_MAX);
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(memory);
    runtime.set_max_stack_size(STACK);
    let clock = Rc::new(Cell::new(Instant::now()));
    let tick = clock.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || {
        if CPU_SPENT.load(Ordering::SeqCst) {
            return false;
        }
        let over = tick.get().elapsed() >= cpu;
        CPU_SPENT.store(over, Ordering::SeqCst);
        over
    })));
    let context = Context::full(&runtime).map_err(|e| e.to_string())?;
    let broken = Rc::new(Cell::new(false));
    let writer = stream.try_clone().map_err(|e| e.to_string())?;
    let failed = broken.clone();
    let control = context.with(|ctx| -> Result<_, String> {
        let send_frame = Function::new(ctx.clone(), move |text: String| {
            if send(&writer, &text).is_err() {
                failed.set(true);
            }
        })
        .map_err(|e| e.to_string())?;
        let bootstrap: Function = ctx
            .eval(include_str!("bridge.js"))
            .map_err(|e| e.to_string())?;
        let control: Object = bootstrap
            .call((send_frame, start.to_string()))
            .map_err(|e| e.to_string())?;
        Ok(Persistent::save(&ctx, control))
    })?;
    clock.set(Instant::now());
    loop {
        while runtime.is_job_pending() {
            if runtime.execute_pending_job().is_err() {
                return Err("a pending job failed".into());
            }
        }
        if broken.get() {
            return Ok(PROTOCOL);
        }
        let completion = context.with(|ctx| -> rquickjs::Result<Option<String>> {
            let object = control.clone().restore(&ctx)?;
            let step: Function = object.get("step")?;
            step.call((CPU_SPENT.load(Ordering::SeqCst),))
        });
        let completion = completion.map_err(|e| e.to_string())?;
        if broken.get() {
            return Ok(PROTOCOL);
        }
        if let Some(completion) = completion {
            return Ok(match completion.as_str() {
                "returned" => RETURNED,
                "threw" => THREW,
                "stalled" => STALLED,
                _ => LIMIT,
            });
        }
        let Some(response) = read(stream) else {
            return Ok(PROTOCOL);
        };
        clock.set(Instant::now());
        context
            .with(|ctx| -> rquickjs::Result<()> {
                let object = control.clone().restore(&ctx)?;
                let deliver: Function = object.get("deliver")?;
                deliver.call((response.to_string(),))
            })
            .map_err(|e| e.to_string())?;
    }
}
