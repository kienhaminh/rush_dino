mod supervisor;

use rquickjs::{Context, Function, Object, Persistent, Runtime};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    io::{self, BufRead, Read, Write},
    rc::Rc,
    time::{Duration, Instant},
};

fn frame(input: &mut impl BufRead) -> Result<Value, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    let count = input.take(256 * 1024 + 1).read_until(b'\n', &mut bytes)?;
    if count == 0 || count > 256 * 1024 || bytes.last() != Some(&b'\n') {
        return Err("invalid or oversized frame".into());
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let request = frame(&mut input)?;
    let source = request["source"].as_str().ok_or("missing source")?;
    if source.len() > 64 * 1024 {
        return Err("source_limit".into());
    }
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(64 * 1024 * 1024);
    runtime.set_max_stack_size(512 * 1024);
    let cpu_start = Rc::new(Cell::new(Instant::now()));
    let interrupt_start = cpu_start.clone();
    let cpu_ms = request["cpuMs"].as_u64().unwrap_or(10_000).min(10_000);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        interrupt_start.get().elapsed() >= Duration::from_millis(cpu_ms)
    })));
    let context = Context::full(&runtime)?;
    let control = context.with(|ctx| -> Result<_, Box<dyn std::error::Error>> {
        let send = Function::new(ctx.clone(), |message: String| {
            let mut output = io::stdout().lock();
            writeln!(output, "{message}").expect("supervisor pipe closed");
            output.flush().expect("supervisor pipe closed");
        })?;
        let bootstrap: Function = ctx.eval(include_str!("bridge.js"))?;
        let control: Object = bootstrap.call((send, request.to_string()))?;
        Ok(Persistent::save(&ctx, control))
    })?;
    loop {
        while runtime.is_job_pending() {
            runtime
                .execute_pending_job()
                .map_err(|_| "pending_job_failed")?;
        }
        let done = context.with(|ctx| -> rquickjs::Result<bool> {
            let object = control.clone().restore(&ctx)?;
            let done: Function = object.get("done")?;
            done.call(())
        })?;
        if done {
            break;
        }
        let response = frame(&mut input)?;
        cpu_start.set(Instant::now());
        context.with(|ctx| -> rquickjs::Result<()> {
            let object = control.clone().restore(&ctx)?;
            let deliver: Function = object.get("deliver")?;
            deliver.call((response.to_string(),))
        })?;
    }
    Ok(())
}

fn main() {
    let result = if std::env::args().nth(1).as_deref() == Some("--serve") {
        supervisor::serve()
    } else {
        run()
    };
    if let Err(error) = result {
        println!(
            "{}",
            json!({"kind":"worker_error", "message":error.to_string()})
        );
        std::process::exit(1);
    }
}
