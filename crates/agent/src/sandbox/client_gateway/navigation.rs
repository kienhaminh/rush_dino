//! One pending decision per desktop connection. Speculation only sends a
//! tool-free review request. It never asks the client for pixels or input.
use crate::{
    boundary_review::{self, Review},
    tool_contract::ToolContext,
};
use rushdino_common::digest::sha256_hex;
use rushdino_providers::Provider;
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
struct PendingReview(tokio::task::JoinHandle<Review>);

impl Drop for PendingReview {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) const SYSTEM: &str = concat!(
    include_str!("../../../../catalog/prompts/jobs/authorization/computer.md"),
    "For approval return exactly ALLOW and nothing else."
);
pub(super) fn review_system(args: &Value) -> &'static str {
    if args["operation"] == "realtime" && args.get("labels").is_none() {
        concat!(
            include_str!("../../../../catalog/prompts/jobs/authorization/computer.md"),
            "Require explicit operator authorization for realtime control and streaming this background window to ChatGPT. Review the full goal in text, the original operator request. Allow only bounded, reversible navigation using up to 8 button presses. ChatGPT chooses one uniquely labeled button at a time from fresh observations of this window. Deny sensitive content, typing, dialogs, changes to data or settings, and external effects. Reply exactly ALLOW for approval."
        )
    } else if args["operation"] == "realtime" {
        concat!(
            include_str!("../../../../catalog/prompts/jobs/authorization/computer.md"),
            include_str!("../../../../catalog/prompts/jobs/authorization/computer-clicks.md"),
            "For realtime require explicit operator authorization to stream only this background window to ChatGPT and perform the ordered clicks. Reject sensitive content, dialogs and external effects."
        )
    } else if args["operation"] == "clicks" {
        concat!(
            include_str!("../../../../catalog/prompts/jobs/authorization/computer.md"),
            include_str!("../../../../catalog/prompts/jobs/authorization/computer-clicks.md")
        )
    } else {
        SYSTEM
    }
}

const INSERT: &str = concat!(
    include_str!("../../../../catalog/prompts/jobs/authorization/computer.md"),
    include_str!("../../../../catalog/prompts/jobs/authorization/computer-insert.md")
);

#[derive(Default)]
pub(super) struct Navigation(Mutex<Option<Pending>>);

struct Pending {
    run: String,
    actor: String,
    request: String,
    provider: Weak<Provider>,
    created: Instant,
    next: Next,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Previous {
    Listed,
    Tree(u64),
    Click(u64),
    Other,
}

impl Previous {
    pub fn from_args(args: &Value) -> Self {
        if args["action"] == "background_windows" {
            return Self::Listed;
        }
        if args["action"] == "background" && args["live"] == true {
            match (args["operation"].as_str(), args["window_id"].as_u64()) {
                (Some("tree"), Some(id)) => return Self::Tree(id),
                (Some("click"), Some(id)) => return Self::Click(id),
                _ => {}
            }
        }
        Self::Other
    }
}

enum Next {
    Observation {
        window: u64,
        frame: String,
        operation: &'static str,
    },
    Tree {
        args: Value,
        task: PendingReview,
    },
    Scroll {
        window: u64,
        frame: String,
        delta: i32,
    },
}

impl Pending {
    fn matches(&self, ctx: &ToolContext) -> bool {
        self.created.elapsed() < Duration::from_secs(20)
            && ctx.run_id.as_ref() == Some(&self.run)
            && ctx.actor_id == self.actor
            && ctx
                .action_request
                .as_ref()
                .is_some_and(|r| self.request == sha256_hex(r.as_bytes()))
            && ctx
                .turn_provider
                .as_ref()
                .is_some_and(|p| Weak::ptr_eq(&self.provider, &Arc::downgrade(p)))
    }
}

pub(super) struct Decision {
    pub verdict: Review,
    pub local: bool,
    pub scroll: Option<i32>,
}
impl Decision {
    fn reviewed(verdict: Review) -> Self {
        Self {
            verdict,
            local: false,
            scroll: None,
        }
    }
    fn local() -> Self {
        Self {
            local: true,
            ..Self::reviewed(Review::Allow)
        }
    }
}

fn type_answer(text: &str) -> Decision {
    if let Some(delta) = text
        .trim()
        .strip_prefix("ALLOW_SCROLL ")
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|v| (1..=100).contains(&v.unsigned_abs()))
    {
        return Decision {
            scroll: Some(delta),
            ..Decision::reviewed(Review::Allow)
        };
    }
    Decision::reviewed(boundary_review::parse(text))
}

fn named_in_request<'a>(window: &'a Value, key: &str, request: &str) -> Option<&'a str> {
    window[key]
        .as_str()
        .filter(|name| name.len() >= 3 && request.contains(name))
}

// Never fall back to the first window, a title match or a partial name.
pub(super) fn unique_app_window(value: &Value, app: &Value) -> Option<u32> {
    let mut matches = value["windows"]
        .as_array()?
        .iter()
        .filter(|w| w["app"] == *app);
    let id = matches.next()?["window_id"].as_u64()?;
    if matches.next().is_some() || id == 0 {
        return None;
    }
    u32::try_from(id).ok()
}

fn target<'a>(value: &'a Value, request: &str) -> Option<&'a Value> {
    let windows = value["windows"].as_array()?;
    let window = if let [only] = windows.as_slice() {
        only
    } else {
        let mut named = windows.iter().filter(|w| {
            ["title", "app"]
                .iter()
                .any(|key| named_in_request(w, key, request).is_some())
        });
        let first = named.next()?;
        if named.next().is_some() {
            return None;
        }
        first
    };
    window["window_id"]
        .as_u64()
        .filter(|id| (1..=u32::MAX as u64).contains(id))?;
    Some(window)
}

// Only echo names already present in the operator request. Never serialize
// other windows or attach review evidence to the client command.
fn tree_review(window: &Value, request: &str, mut action: Value) -> Value {
    for key in ["app", "title"] {
        if let Some(name) = named_in_request(window, key, request) {
            action["listed_window"][key] = json!(name);
        }
    }
    action
}

impl Navigation {
    pub async fn decide(&self, ctx: &ToolContext, args: &Value, local_candidate: bool) -> Decision {
        let pending = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if local_candidate && matches!(args["operation"].as_str(), Some("move" | "cursor_position"))
        {
            return Decision::local();
        }
        let mut review = args.clone();
        if let Some(p) = pending.filter(|p| p.matches(ctx)) {
            match p.next {
                Next::Tree {
                    args: expected,
                    mut task,
                } if expected == *args => {
                    return Decision::reviewed((&mut task.0).await.unwrap_or(Review::Uncertain))
                }
                Next::Observation {
                    window,
                    frame,
                    operation,
                } if args["live"] == true
                    && args["window_id"] == window
                    && args["frame_id"] == frame
                    && matches!(
                        args["operation"].as_str(),
                        Some("click" | "clicks" | "realtime")
                    ) =>
                {
                    // Evidence only. The entire proposed action still goes to the reviewer.
                    review["previous_completed_on_same_window"] = json!(operation);
                }
                Next::Scroll {
                    window,
                    frame,
                    delta,
                } if local_candidate
                    && args["window_id"] == window
                    && args["frame_id"] == frame
                    && args["delta_y"] == delta =>
                {
                    return Decision::local()
                }
                _ => {}
            }
        }
        if args["operation"] == "type" && args["live"] == true {
            return type_answer(&boundary_review::computer_answer(ctx, INSERT, review, 120).await);
        }
        Decision::reviewed(
            boundary_review::review_computer(ctx, review_system(args), review, 120).await,
        )
    }

    pub fn prepare(
        &self,
        ctx: &ToolContext,
        previous: Previous,
        scroll: Option<i32>,
        value: &Value,
    ) {
        let (Some(run), Some(request), Some(provider)) =
            (&ctx.run_id, &ctx.action_request, &ctx.turn_provider)
        else {
            return;
        };
        let next = if previous == Previous::Listed {
            let Some(window) = target(value, request) else {
                return;
            };
            let args = json!({"action":"background","operation":"tree","live":true,"window_id":window["window_id"]});
            let candidate = tree_review(window, request, args.clone());
            let context = ToolContext {
                turn_provider: Some(provider.clone()),
                action_request: Some(request.clone()),
                run_id: Some(run.clone()),
                desktop_turn: true,
                ..Default::default()
            };
            let task = PendingReview(tokio::spawn(async move {
                boundary_review::review_computer(&context, SYSTEM, candidate, 120).await
            }));
            Next::Tree { args, task }
        } else {
            let (Some(window), Some(frame)) =
                (value["window_id"].as_u64(), value["frame_id"].as_str())
            else {
                return;
            };
            if frame.is_empty()
                || frame.len() > 64
                || value.get("action_skipped").is_some()
                || value.get("error").is_some()
            {
                return;
            }
            let frame = frame.to_owned();
            match previous {
                Previous::Tree(id) if id == window && value["elements"].is_array() => {
                    Next::Observation {
                        window,
                        frame,
                        operation: "live tree of the listed window",
                    }
                }
                Previous::Click(id) if id == window && value["ok"] == true => Next::Observation {
                    window,
                    frame,
                    operation: "live button click",
                },
                Previous::Other if value["ok"] == true => {
                    let Some(delta) = scroll else { return };
                    Next::Scroll {
                        window,
                        frame,
                        delta,
                    }
                }
                _ => return,
            }
        };
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Pending {
            run: run.clone(),
            actor: ctx.actor_id.clone(),
            request: sha256_hex(request.as_bytes()),
            provider: Arc::downgrade(provider),
            created: Instant::now(),
            next,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_providers::{types::AnthropicAuth, AnthropicProvider};

    #[test]
    fn only_one_exact_app_can_supply_a_tree() {
        let app = json!("Mail");
        let mut list = json!({"windows":[{"app":"Mail Pro","title":"Mail","window_id":1}]});
        assert_eq!(unique_app_window(&list, &app), None);
        let entry = json!({"app":"Mail","window_id":9});
        list["windows"].as_array_mut().unwrap().push(entry.clone());
        assert_eq!(unique_app_window(&list, &app), Some(9));
        list["windows"].as_array_mut().unwrap().push(entry);
        assert_eq!(unique_app_window(&list, &app), None);
    }

    #[test]
    fn require_explicit_bounded_grant_and_unambiguous_target() {
        for answer in [
            "ALLOW_SCROLL 0",
            "ALLOW_SCROLL 101",
            "ALLOW_SCROLL -101",
            "ALLOW_SCROLL 10 more",
            "DENY",
        ] {
            let d = type_answer(answer);
            assert!(d.scroll.is_none());
            assert_ne!(d.verdict, Review::Allow);
        }
        assert_eq!(type_answer("ALLOW_SCROLL -100").scroll, Some(-100));
        assert_eq!(type_answer("ALLOW").scroll, None);
        let list =
            json!({"windows":[{"window_id":2,"app":"Notes"},{"window_id":3,"app":"TextEdit"}]});
        let window = target(&list, "open TextEdit").unwrap();
        assert_eq!(window["window_id"], 3);
        assert_eq!(
            tree_review(window, "open TextEdit", json!({})),
            json!({"listed_window":{"app":"TextEdit"}})
        );
        assert_eq!(
            tree_review(
                &json!({"title":"private", "app":"Notes"}),
                "open window 7",
                json!({})
            ),
            json!({})
        );
        assert_eq!(target(&list, "open TextEdit and Notes"), None);
        assert_eq!(target(&list, "other app"), None);
    }

    fn context() -> ToolContext {
        ToolContext {
            run_id: Some("one".into()),
            actor_id: "bot".into(),
            action_request: Some("type then scroll".into()),
            turn_provider: Some(Arc::new(Provider::Anthropic(AnthropicProvider::new(
                "mock".into(),
                AnthropicAuth::ApiKey {
                    api_key: "test".into(),
                },
            )))),
            ..Default::default()
        }
    }

    #[test]
    fn evidence_requires_a_matching_successful_observation() {
        let nav = Navigation::default();
        let ctx = context();
        let tree = Previous::from_args(
            &json!({"action":"background","live":true,"operation":"tree","window_id":8}),
        );
        let reply = json!({"window_id":8,"frame_id":"f1","elements":[]});
        nav.prepare(&ctx, tree, None, &reply);
        assert!(matches!(
            nav.0.lock().unwrap().take().unwrap().next,
            Next::Observation { window: 8, .. }
        ));
        nav.prepare(&ctx, Previous::Tree(9), None, &reply);
        nav.prepare(&ctx, Previous::Click(8), None, &reply);
        nav.prepare(
            &ctx,
            tree,
            None,
            &json!({"window_id":8,"frame_id":"f1","action_skipped":"changed","elements":[]}),
        );
        assert!(nav.0.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn consume_once_and_isolate_run_actor_request_and_provider() {
        let nav = Navigation::default();
        let ctx = context();
        let reply = json!({"window_id":8,"frame_id":"a","ok":true});
        let args = json!({"action":"background","operation":"scroll","window_id":8,"frame_id":"a","delta_y":100,"live":true,"x":4,"y":5});
        nav.prepare(&ctx, Previous::Other, Some(100), &reply);
        let mut same = ctx.clone();
        same.action_request = Some("type then scroll".into());
        assert!(nav.decide(&same, &args, true).await.local);
        assert!(nav.0.lock().unwrap().is_none());
        for altered in [
            ToolContext {
                run_id: Some("two".into()),
                ..ctx.clone()
            },
            ToolContext {
                actor_id: "peer".into(),
                ..ctx.clone()
            },
            ToolContext {
                action_request: Some("stop".into()),
                ..ctx.clone()
            },
            context(),
        ] {
            nav.prepare(&ctx, Previous::Other, Some(100), &reply);
            let mut p = nav.0.lock().unwrap().take().unwrap();
            assert!(!p.matches(&altered));
            p.created -= Duration::from_secs(21);
            assert!(!p.matches(&ctx));
        }
    }
}
