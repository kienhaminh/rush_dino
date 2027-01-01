//! The desktop supplies the native backend. Headless clients never advertise this tool.
use crate::{RemoteToolSpec, computer as computer_use};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Mutex;

use crate::{LocalTool, LocalToolContext};

type Backend = fn(&str, &str, computer_use::Action, &LocalToolContext) -> Result<Value, String>;
pub struct ComputerUseTool(pub Backend);

#[async_trait]
impl LocalTool for ComputerUseTool {
    fn spec(&self) -> RemoteToolSpec {
        computer_use::realtime_spec()
    }

    async fn execute(&self, ctx: &LocalToolContext, mut args: Value) -> Result<Value, String> {
        // Never queue stale clicks behind another action, even across gateway connections.
        static ACTIVE: Mutex<()> = Mutex::new(());
        let session = args
            .as_object_mut()
            .and_then(|m| m.remove("_session_id"))
            .and_then(|value| match value {
                Value::String(session) => Some(session),
                _ => None,
            })
            .filter(|s| !s.trim().is_empty() && s.len() <= 256 && !s.contains('\0'))
            .ok_or("Missing computer control session")?;
        let bot = args
            .as_object_mut()
            .and_then(|map| map.remove("_bot_name"))
            .and_then(|v| v.as_str().map(str::to_owned))
            .filter(|name| {
                !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
            })
            .unwrap_or_else(|| "Bot".to_owned());
        let local = args
            .as_object_mut()
            .and_then(|m| m.remove("_local_navigation"));
        let action = computer_use::parse(args)?;
        if let Some(flag) = local
            && (flag != true || !action.local_navigation())
        {
            return Err("Action outside local navigation scope".into());
        }
        let backend = self.0;
        let ctx = ctx.clone();
        let guard = ctx.cancel.clone().drop_guard();
        let result = tokio::task::spawn_blocking(move || {
            let _running = ACTIVE
                .try_lock()
                .map_err(|_| "Another computer action is in progress")?;
            if ctx.cancel.is_cancelled() {
                return Err("Computer action cancelled".into());
            }
            backend(&session, &bot, action, &ctx)
        })
        .await
        .map_err(|_| "Computer action failed")?;
        guard.disarm();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Both tests exercise the process-wide, nonblocking desktop lease.
    static DESKTOP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn local_navigation_rejects_insertion_and_large_scroll_before_execution() {
        let _lease = DESKTOP.lock().await;
        let ctx = LocalToolContext {
            policy: Default::default(),
            cancel: Default::default(),
            request_id: "nav".into(),
        };
        let tool = ComputerUseTool(|_, _, _, _| Ok(json!("executed")));
        let mut args = json!({"action":"background","window_id":4,"operation":"scroll","x":2,"y":3,"delta_y":101,"live":true,"frame_id":"one","_session_id":"run","_local_navigation":true});
        assert!(tool.execute(&ctx, args.clone()).await.is_err());
        args["delta_y"] = json!(100);
        assert_eq!(tool.execute(&ctx, args.clone()).await.unwrap(), "executed");
        args.as_object_mut().unwrap().remove("delta_y");
        args["operation"] = json!("type");
        args["text"] = json!("hello");
        assert!(tool.execute(&ctx, args).await.is_err());
    }

    #[tokio::test]
    async fn requires_session_and_checks_arguments_before_native_execution() {
        let _lease = DESKTOP.lock().await;
        let ctx = LocalToolContext {
            policy: Default::default(),
            cancel: Default::default(),
            request_id: "test".into(),
        };
        let tool = ComputerUseTool(|owner, bot, action, _| {
            assert_eq!(bot, "Bot");
            assert!(matches!(action, computer_use::Action::CursorPosition {}));
            Ok(json!(owner))
        });
        assert!(
            tool.execute(&ctx, json!({"action":"cursor_position"}))
                .await
                .is_err()
        );
        assert!(
            tool.execute(&ctx, json!({"action":"click","_session_id":"a"}))
                .await
                .is_err()
        );
        assert_eq!(
            tool.execute(&ctx, json!({"action":"cursor_position","_session_id":"a"}))
                .await
                .unwrap(),
            "a"
        );
    }
}
