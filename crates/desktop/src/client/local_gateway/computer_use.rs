//! Bind the macOS desktop controller to authenticated local-tool invocations.
use rushdino_client_rpc::computer_use::{Action, BackgroundOperation};
use rushdino_local_client::{
    LocalToolContext, LocalToolRegistry, tools::computer_use::ComputerUseTool,
};
use rushdino_realtime::{Task, Window};
use serde_json::Value;
use serde_json::json;
use std::ffi::{CStr, CString, c_char, c_void};

unsafe extern "C" {
    fn rd_computer_available() -> bool;
    fn rd_computer_realtime_allowed(target: i32) -> bool;
    fn rd_computer_execute(
        owner: *const c_char,
        action: *const c_char,
        context: *const c_void,
        cancelled: extern "C" fn(*const c_void) -> bool,
    ) -> *mut c_char;
    fn rd_computer_free(reply: *mut c_char);
}

pub(super) fn register(registry: &LocalToolRegistry) {
    // SAFETY: reads only OS version availability.
    if unsafe { rd_computer_available() } {
        registry.register(ComputerUseTool(execute));
    }
}

extern "C" fn cancelled(context: *const c_void) -> bool {
    // SAFETY: the callback is only invoked synchronously inside execute.
    unsafe { (*context.cast::<LocalToolContext>()).cancel.is_cancelled() }
}

fn execute(
    owner: &str,
    bot: &str,
    action: Action,
    context: &LocalToolContext,
) -> Result<Value, String> {
    if let Action::Background {
        window_id,
        operation: BackgroundOperation::Realtime,
        live: Some(true),
        frame_id: Some(frame),
        labels,
        text: Some(request),
        show_cursor,
        ..
    } = &action
    {
        let mut window = LiveWindow {
            owner,
            bot,
            context,
            id: *window_id,
            pid: 0,
            show_cursor: *show_cursor,
        };
        let pid = window
            .check(frame)
            .map_err(|err| err.to_string())?
            .ok_or("Window changed; refresh the live tree")?;
        window.pid = pid;
        let task = Task {
            pid,
            window: *window_id,
            operator_request: request,
            labels: labels.as_deref().unwrap_or_default(),
            calculator_seed: None,
        };
        // ComputerUseTool runs this backend on a blocking worker, off the AppKit queue.
        return tokio::runtime::Handle::current().block_on(async{
            tokio::select!{
                biased;
                _=context.cancel.cancelled()=>Err("Realtime control cancelled".to_owned()),
                result=rushdino_realtime::run(task,&mut window)=>result.map_err(|error|format!("Realtime stopped: {error}. Inspect the current window before retrying.")),
            }
        });
    }
    native(
        owner,
        bot,
        serde_json::to_value(action).map_err(|_| "Invalid computer action")?,
        context,
    )
}

struct LiveWindow<'a> {
    owner: &'a str,
    bot: &'a str,
    context: &'a LocalToolContext,
    id: u32,
    pid: i32,
    show_cursor: bool,
}
impl LiveWindow<'_> {
    fn invoke(&self, mut action: Value) -> anyhow::Result<Value> {
        action["show_cursor"] = Value::Bool(self.show_cursor);
        action["_realtime"] = Value::Bool(true);
        native(self.owner, self.bot, action, self.context).map_err(anyhow::Error::msg)
    }
    fn check(&self, frame: &str) -> anyhow::Result<Option<i32>> {
        let watch = self.invoke(json!({
            "action":"background", "operation":"watch", "window_id":self.id,
            "live":true, "frame_id":frame
        }))?;
        match watch["changed"].as_bool() {
            Some(false) => Ok(Some(serde_json::from_value(watch["pid"].clone())?)),
            Some(true) => Ok(None),
            None => anyhow::bail!("Missing window watch status"),
        }
    }
}
impl Window for LiveWindow<'_> {
    fn observe(&mut self) -> anyhow::Result<Value> {
        self.invoke(
            json!({"action":"background","operation":"tree","live":true,"window_id":self.id}),
        )
    }
    fn current(&mut self, frame: &str) -> anyhow::Result<bool> {
        Ok(self.check(frame)?.is_some())
    }
    fn click(&mut self, action: Value) -> anyhow::Result<Value> {
        self.invoke(action)
    }
    fn cancelled(&self) -> bool {
        // SAFETY: runs on the blocking worker, never on the AppKit queue.
        self.context.cancel.is_cancelled() || !unsafe { rd_computer_realtime_allowed(self.pid) }
    }
}

fn native(
    owner: &str,
    bot: &str,
    mut payload: Value,
    context: &LocalToolContext,
) -> Result<Value, String> {
    let owner = CString::new(owner).map_err(|_| "Invalid computer session")?;
    if payload["action"] == "background" {
        payload["_bot_name"] = Value::String(bot.to_owned());
    }
    let action = CString::new(serde_json::to_vec(&payload).map_err(|_| "Invalid computer action")?)
        .map_err(|_| "Invalid computer action")?;
    // SAFETY: strings and cancellation context live until the call returns. The bridge
    // returns a newly allocated, NUL-terminated JSON string or null on encoding failure.
    let reply = unsafe {
        rd_computer_execute(
            owner.as_ptr(),
            action.as_ptr(),
            std::ptr::from_ref(context).cast(),
            cancelled,
        )
    };
    if reply.is_null() {
        return Err("No response from macOS".into());
    }
    // SAFETY: parse into owned data before releasing the native allocation exactly once.
    let result: Result<Value, _> = unsafe {
        let result = serde_json::from_slice(CStr::from_ptr(reply).to_bytes());
        rd_computer_free(reply);
        result
    };
    let value = result.map_err(|_| "Invalid response from macOS")?;
    if let Some(message) = value.get("error").and_then(Value::as_str) {
        return Err(message.to_owned());
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_macs_advertise_control_only_on_the_desktop() {
        let registry = LocalToolRegistry::new();
        rushdino_local_client::tools::register_default_tools(&registry);
        assert!(registry.get("computer_use").is_none());
        register(&registry);
        // SAFETY: this predicate reads the host OS version only.
        if unsafe { rd_computer_available() } {
            let spec = registry.get("computer_use").unwrap().spec();
            assert!(!spec.concurrency_safe);
            assert_eq!(spec, rushdino_client_rpc::computer_use::realtime_spec());
        }
    }
}
