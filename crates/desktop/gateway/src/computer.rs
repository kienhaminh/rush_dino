//! Shared contract for operations on the connected desktop.
//! Session ownership comes from the gateway, never from model arguments.
use crate::RemoteToolSpec;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const NAME: &str = "computer_use";

pub fn realtime_spec() -> RemoteToolSpec {
    let mut spec = ordered_realtime_spec();
    spec.parameters["x-realtime-goal"] = json!(true);
    spec.parameters["properties"]["labels"]["description"] = json!(
        "For clicks or ordered realtime, list 2–8 exact button names from the live tree in order. For adaptive realtime omit labels. Omit x, y, text and label."
    );
    spec
}

pub fn ordered_realtime_spec() -> RemoteToolSpec {
    let mut spec = spec();
    spec.timeout_secs = Some(60);
    spec.parameters["properties"]["operation"]["enum"]
        .as_array_mut()
        .unwrap()
        .push(json!("realtime"));
    spec.parameters["properties"]["labels"]["description"] = json!(
        "For clicks or realtime, supply 2–8 exact button names in order from the same live tree. Omit x, y, text and label."
    );
    spec
}

pub fn spec() -> RemoteToolSpec {
    let mut spec = live_spec();
    spec.parameters["x-window-watch"] = json!(true);
    let fields = &mut spec.parameters["properties"];
    fields["operation"]["enum"]
        .as_array_mut()
        .unwrap()
        .push(json!("clicks"));
    fields["observe"]["description"] = json!(
        "Only for execute or clicks. For clicks the default is always (one final image). Use after_change to skip an unchanged result."
    );
    fields["labels"] = json!({
        "type":"array", "minItems":2, "maxItems":8, "items":{"type":"string","minLength":1,"maxLength":256},
        "description":"For clicks, list 2–8 exact button names in order from the same live tree. Each must identify one button. Repeats allowed. Omit x, y and label."
    });
    spec
}

pub fn live_spec() -> RemoteToolSpec {
    let mut spec = background_spec();
    spec.parameters["x-local-navigation"] = json!(true);
    let fields = &mut spec.parameters["properties"];
    fields["live"] = json!({"type":"boolean","description":"For a live background task start with tree and live=true. Keep live=true on click, type and scroll. Each returns a new frame_id and changed images automatically. Use live screenshot to refresh. Finish promptly."});
    fields["frame_id"] = json!({"type":"string","minLength":1,"maxLength":64,"description":"For live click, type or scroll copy the latest frame_id for this window. Never reuse a stale frame."});
    spec
}

pub fn background_spec() -> RemoteToolSpec {
    let mut spec = supported_spec(true);
    let fields = &mut spec.parameters["properties"];
    fields["action"]["enum"]
        .as_array_mut()
        .unwrap()
        .extend([json!("background_windows"), json!("background")]);
    fields["operation"] = json!({"type":"string","enum":["tree","move","click","type","scroll","screenshot","cursor_position"]});
    fields["show_cursor"] = json!({"type":"boolean","default":true,"description":"Show the bot's own pointer for background operations."});
    spec
}

/// Pre-background devices may support execute, tree and press. Never copy an
/// untrusted device's schema or description into a model request.
pub fn supported_spec(extended: bool) -> RemoteToolSpec {
    let coordinate = json!({"type":"integer","minimum":-65535,"maximum":65535});
    let id = json!({"type":"integer","minimum":1,"maximum":u32::MAX});
    let delta = json!({"type":"integer","minimum":-1500,"maximum":1500});
    let mut spec = RemoteToolSpec {
        name: NAME.into(),
        category: Some("computer".into()),
        concurrency_safe: false,
        timeout_secs: Some(15),
        description: "Control the connected Mac.".into(),
        parameters: json!({
            "type":"object","additionalProperties":false,"required":["action"],
            "properties":{
                "action":{"type":"string","enum":["list_displays","list_windows","screenshot","inspect","cursor_position","move","click","drag","scroll","type","key","open_app","focus_window","wait","finish"]},
                "x": coordinate,"y":coordinate,"end_x":coordinate,"end_y":coordinate,
                "display_id":id,"window_id":id,
                "button":{"type":"string","enum":["left","right","middle"]},
                "count":{"type":"integer","minimum":1,"maximum":3},
                "delta_x":delta,"delta_y":delta,
                "text":{"type":"string","minLength":1,"maxLength":4096},
                "key":{"type":"string","maxLength":64,"description":"One letter, digit, enter, tab, escape, space, backspace, delete, left, right, up, down, home, end, pageup or pagedown. Optional cmd, ctrl, alt, shift prefixes, e.g. cmd+shift+a."},
                "app":{"type":"string","minLength":1,"maxLength":128},
                "duration_ms":{"type":"integer","minimum":1,"maximum":5000}
            }
        }),
    };
    if !extended {
        return spec;
    }
    let fields = &mut spec.parameters["properties"];
    let mut item = fields.clone();
    item.as_object_mut()
        .unwrap()
        .retain(|name, _| !matches!(name.as_str(), "display_id" | "window_id" | "app"));
    item["action"]["enum"] = json!(["move", "click", "drag", "scroll", "type", "key", "wait"]);
    fields["action"]["enum"].as_array_mut().unwrap().extend([
        json!("tree"),
        json!("press"),
        json!("execute"),
    ]);
    fields["element_id"] = json!({"type":"string","maxLength":64});
    fields["label"] = json!({"type":"string","minLength":1,"maxLength":256});
    fields["actions"] = json!({"type":"array","minItems":1,"maxItems":8,
      "items":{"type":"object","required":["action"],"properties":item,"additionalProperties":false}});
    fields["observe"] = json!({"type":"string","enum":["after_change","always"]});
    spec
}

#[derive(Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Observe {
    #[default]
    AfterChange,
    Always,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundOperation {
    /// Gateway only. Never advertised in the model action enum.
    Watch,
    Tree,
    Move,
    Click,
    Clicks,
    Realtime,
    Type,
    Scroll,
    Screenshot,
    CursorPosition,
}

fn show_cursor_default() -> bool {
    true
}

fn one() -> u8 {
    1
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    BackgroundWindows {},
    Background {
        window_id: u32,
        operation: BackgroundOperation,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        live: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta_y: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        labels: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        observe: Option<Observe>,
        #[serde(default = "show_cursor_default")]
        show_cursor: bool,
    },
    ListDisplays {},
    ListWindows {},
    Screenshot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display_id: Option<u32>,
    },
    Inspect {
        x: i32,
        y: i32,
    },
    CursorPosition {},
    Move {
        x: i32,
        y: i32,
    },
    Click {
        x: i32,
        y: i32,
        #[serde(default)]
        button: Button,
        #[serde(default = "one")]
        count: u8,
    },
    Drag {
        x: i32,
        y: i32,
        end_x: i32,
        end_y: i32,
    },
    Scroll {
        x: i32,
        y: i32,
        #[serde(default)]
        delta_x: i32,
        #[serde(default)]
        delta_y: i32,
    },
    Type {
        text: String,
    },
    Key {
        key: String,
    },
    OpenApp {
        app: String,
    },
    FocusWindow {
        window_id: u32,
    },
    Wait {
        duration_ms: u32,
    },
    Finish {},
    Tree {},
    Press {
        element_id: String,
        label: String,
    },
    Execute {
        actions: Vec<Action>,
        #[serde(default)]
        observe: Observe,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display_id: Option<u32>,
    },
}

impl Action {
    /// Eligibility only. Scrolling additionally needs a matching reviewer grant.
    /// Local checks still enforce session ownership, window bounds and the
    /// single-use frame. The virtual pointer cannot dispatch a system event.
    pub fn local_navigation(&self) -> bool {
        matches!(self, Self::Background { operation: BackgroundOperation::Move | BackgroundOperation::CursorPosition, .. }
            | Self::Background { operation: BackgroundOperation::Scroll, live: Some(true), frame_id: Some(_),delta_y: Some(-100..=-1 | 1..=100), .. })
    }

    pub fn needs_review(&self) -> bool {
        !matches!(
            self,
            Self::ListDisplays {} | Self::Wait { .. } | Self::CursorPosition {} | Self::Finish {}
        )
    }
}

fn valid_key(key: &str) -> bool {
    let mut parts = key.rsplit('+');
    let base = parts.next().unwrap_or_default();
    let mut seen = Vec::new();
    (matches!(
        base,
        "enter"
            | "tab"
            | "escape"
            | "space"
            | "backspace"
            | "delete"
            | "left"
            | "right"
            | "up"
            | "down"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
    ) || (base.len() == 1 && base.as_bytes()[0].is_ascii_alphanumeric()))
        && parts.all(|p| {
            if !matches!(p, "cmd" | "ctrl" | "alt" | "shift") || seen.contains(&p) {
                return false;
            }
            seen.push(p);
            true
        })
}

pub fn parse(args: Value) -> Result<Action, String> {
    // Bound depth before deserializing the recursive wire type. No nested
    // programs, partial validation or effects before the last step validates.
    if args["action"] == "execute" {
        let steps = args["actions"]
            .as_array()
            .filter(|a| (1..=8).contains(&a.len()))
            .ok_or("Supply 1 to 8 desktop steps")?;
        for step in steps {
            if step.get("actions").is_some() || step["action"] == "execute" {
                return Err("Nested desktop programs are unavailable".into());
            }
            check_fields(step)?;
        }
    }
    check_fields(&args)?;
    let mut action: Action = serde_json::from_value(args).map_err(|_| {
        "Invalid computer_use action or fields. Supply only fields used by this action.".to_owned()
    })?;
    validate(&mut action)?;
    Ok(action)
}

fn check_fields(args: &Value) -> Result<(), String> {
    for field in ["x", "y", "end_x", "end_y"] {
        if args
            .get(field)
            .and_then(Value::as_i64)
            .is_some_and(|v| v.unsigned_abs() > 65535)
        {
            return Err(format!("{field} is out of range"));
        }
    }
    if args
        .as_object()
        .is_some_and(|map| map.values().any(Value::is_null))
    {
        return Err("Omit unused computer_use fields".into());
    }
    Ok(())
}

fn validate_text(text: &str) -> Result<(), String> {
    if text.is_empty() || text.chars().count() > 4096 || text.contains('\0') {
        return Err("Supply 1 to 4096 characters without NUL".into());
    }
    Ok(())
}

fn validate(action: &mut Action) -> Result<(), String> {
    match action {
        Action::Background {
            window_id,
            operation,
            live,
            frame_id,
            x,
            y,
            text,
            delta_y,
            label,
            labels,
            observe,
            ..
        } => {
            use BackgroundOperation as Op;
            if *window_id == 0 {
                return Err("Use a window_id from background_windows".into());
            }
            let streaming = *live == Some(true);
            if streaming && matches!(operation, Op::Move | Op::CursorPosition) {
                return Err("Move and cursor_position do not accept live=true".into());
            }
            if matches!(operation, Op::Watch) && !streaming {
                return Err("Window updates require live observation".into());
            }
            let sequence = matches!(operation, Op::Clicks | Op::Realtime);
            if observe.is_some() && !matches!(operation, Op::Clicks) {
                return Err("Only execute and clicks accept observe".into());
            }
            if sequence && !streaming {
                return Err("Clicks and realtime require a live tree".into());
            }
            if (labels.is_some() && !sequence)
                || (labels.is_none() && matches!(operation, Op::Clicks))
            {
                return Err("Labels are required for clicks and optional for realtime only".into());
            }
            if let Some(names) = labels
                && (!(2..=8).contains(&names.len())
                    || names.iter().any(|s| {
                        s.trim().is_empty() || s.len() > 256 || s.chars().any(char::is_control)
                    }))
            {
                return Err("Supply 2 to 8 exact button labels".into());
            }
            let needs_frame = streaming
                && matches!(
                    operation,
                    Op::Watch | Op::Click | Op::Clicks | Op::Realtime | Op::Type | Op::Scroll
                );
            if frame_id.is_some() != needs_frame
                || frame_id.as_ref().is_some_and(|id| {
                    id.is_empty()
                        || id.len() > 64
                        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                return Err(
                    "Use the latest frame_id for live click, clicks, realtime, type, scroll or watch".into(),
                );
            }
            let point = matches!(operation, Op::Move | Op::Click | Op::Type | Op::Scroll);
            if x.is_some() != point
                || y.is_some() != point
                || text.is_some() != matches!(operation, Op::Type | Op::Realtime)
                || delta_y.is_some() != matches!(operation, Op::Scroll)
                || label.is_some() != matches!(operation, Op::Click)
            {
                return Err("Supply only the fields required by this background operation".into());
            }
            if label
                .as_ref()
                .is_some_and(|s| s.trim().is_empty() || s.len() > 256 || s.contains('\0'))
            {
                return Err("Supply the exact control label from the background tree".into());
            }
            if delta_y.is_some_and(|d| !(1..=1500).contains(&d.unsigned_abs())) {
                return Err(
                    "Use a nonzero delta_y from -1500 to 1500 in thousandths of the vertical range"
                        .into(),
                );
            }
            if let Some(text) = text {
                validate_text(text)?;
            }
        }
        Action::Press { element_id, label }
            if label.trim().is_empty()
                || label.len() > 256
                || label.contains('\0')
                || element_id.is_empty()
                || element_id.len() > 64
                || !element_id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-') =>
        {
            return Err("Use an element_id from tree".into());
        }
        Action::Execute {
            actions,
            display_id,
            ..
        } => {
            if *display_id == Some(0) {
                return Err("Invalid display".into());
            }
            let mut chars = 0;
            let mut wait = 0;
            for step in actions {
                validate(step)?;
                match step {
                    Action::Type { text } => chars += text.chars().count(),
                    Action::Wait { duration_ms } => wait += *duration_ms,
                    Action::Move { .. }
                    | Action::Click { .. }
                    | Action::Scroll { .. }
                    | Action::Drag { .. }
                    | Action::Key { .. } => {}
                    _ => return Err("Only pointer, keyboard and wait steps can be batched".into()),
                }
            }
            if chars > 1024 || wait > 1500 {
                return Err("Batch exceeds 1024 characters or 1500ms total wait".into());
            }
        }
        Action::Click { count, .. } if !(1..=3).contains(count) => {
            return Err("count must be 1 to 3".into());
        }
        Action::Wait { duration_ms } if !(1..=5000).contains(duration_ms) => {
            return Err("duration_ms must be 1 to 5000".into());
        }
        Action::Scroll {
            delta_x, delta_y, ..
        } if (*delta_x == 0 && *delta_y == 0)
            || delta_x.unsigned_abs().max(delta_y.unsigned_abs()) > 1500 =>
        {
            return Err("Scroll by 1 to 1500 pixels".into());
        }
        Action::Screenshot {
            display_id: Some(0),
        }
        | Action::FocusWindow { window_id: 0 } => {
            return Err("Use an ID from the current display or window list".into());
        }
        Action::Type { text } => validate_text(text)?,
        Action::OpenApp { app }
            if app.trim().is_empty()
                || app.chars().count() > 128
                || app.starts_with('-')
                || app.contains(['/', ':', '\\'])
                || app.chars().any(char::is_control) =>
        {
            return Err("Supply an installed app name without a path or URL".into());
        }
        Action::Key { key } => {
            key.make_ascii_lowercase();
            if key.len() > 64 || !valid_key(key) {
                return Err("Invalid key or shortcut".into());
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watch_is_a_scoped_wire_operation_only() {
        let mut args = json!({"action":"background","operation":"watch","window_id":7,"live":true,"frame_id":"seen"});
        assert!(parse(args.clone()).is_ok());
        assert!(
            !spec().parameters["properties"]["operation"]["enum"]
                .as_array()
                .unwrap()
                .contains(&json!("watch"))
        );
        args["live"] = json!(false);
        assert!(parse(args.clone()).is_err());
        args["live"] = json!(true);
        args.as_object_mut().unwrap().remove("frame_id");
        assert!(parse(args).is_err());
    }

    #[test]
    fn rejects_mismatched_or_unbounded_arguments() {
        for args in [
            json!({"action":"background_windows","window_id":1}),
            json!({"action":"background","operation":"tree","window_id":0}),
            json!({"action":"background","operation":"tree","window_id":1,"_bot_name":"fake"}),
            json!({"action":"background","operation":"tree","window_id":1,"x":1,"y":1}),
            json!({"action":"background","operation":"screenshot","window_id":1,"display_id":1}),
            json!({"action":"background","operation":"move","window_id":1,"x":1}),
            json!({"action":"background","operation":"click","window_id":1,"x":1,"y":1}),
            json!({"action":"background","operation":"click","window_id":1,"x":1,"y":1,"label":" "}),
            json!({"action":"background","operation":"click","window_id":1,"x":1,"y":1,"label":"é".repeat(129)}),
            json!({"action":"background","operation":"type","window_id":1,"text":"hello"}),
            json!({"action":"background","operation":"type","window_id":1,"x":1,"y":1,"text":""}),
            json!({"action":"background","operation":"scroll","window_id":1,"x":1,"y":1,"delta_y":0}),
            json!({"action":"background","operation":"scroll","window_id":1,"x":1,"y":1,"delta_y":i32::MIN}),
            json!({"action":"execute","actions":[{"action":"background","operation":"tree","window_id":1}]}),
            json!({"action":"list_windows","text":"secret"}),
            json!({"action":"press","element_id":""}),
            json!({"action":"execute","actions":[]}),
            json!({"action":"execute","actions":[{"action":"move","x":0,"y":1},{"action":"open_app","app":"Mail"}]}),
            json!({"action":"execute","actions":[{"action":"execute","actions":[]}]}),
            json!({"action":"execute","actions":[{"action":"key","key":"cmd+cmd+a"}]}),
            json!({"action":"execute","actions":[{"action":"move","x":99999,"y":0}]}),
            json!({"action":"execute","actions":[{"action":"wait","duration_ms":900},{"action":"wait","duration_ms":700}]}),
            json!({"action":"execute","actions":[{"action":"type","text":"a".repeat(1025)}]}),
            json!({"action":"execute","actions":vec![json!({"action":"key","key":"a"});9]}),
            json!({"action":"screenshot","_session_id":"fake"}),
            json!({"action":"screenshot","display_id":null}),
            json!({"action":"click","x":0,"y":0,"count":4}),
            json!({"action":"drag","x":0,"y":0}),
            json!({"action":"scroll","x":0,"y":0,"delta_x":i32::MIN}),
            json!({"action":"inspect","x":0,"y":65536}),
            json!({"action":"type","text":"a".repeat(4097)}),
            json!({"action":"key","key":"cmd+cmd+a"}),
            json!({"action":"wait","duration_ms":5001}),
            json!({"action":"open_app","app":"file:///tmp"}),
        ] {
            assert!(parse(args.clone()).is_err(), "{args}");
        }
    }
    #[test]
    fn every_advertised_action_round_trips_to_the_native_bridge() {
        let examples = [
            json!({"action":"list_displays"}),
            json!({"action":"list_windows"}),
            json!({"action":"screenshot"}),
            json!({"action":"inspect","x":0,"y":20}),
            json!({"action":"cursor_position"}),
            json!({"action":"move","x":5,"y":12}),
            json!({"action":"click","x":5,"y":12,"button":"right","count":2}),
            json!({"action":"drag","x":5,"y":12,"end_x":300,"end_y":300}),
            json!({"action":"scroll","x":5,"y":12,"delta_x":0,"delta_y":-120}),
            json!({"action":"type","text":"Đà Nẵng"}),
            json!({"action":"key","key":"cmd+c"}),
            json!({"action":"open_app","app":"TextEdit"}),
            json!({"action":"focus_window","window_id":42}),
            json!({"action":"wait","duration_ms":30}),
            json!({"action":"finish"}),
            json!({"action":"tree"}),
            json!({"action":"press","element_id":"abc-123","label":"Show details"}),
            json!({"action":"execute","actions":[{"action":"key","key":"enter"}],"observe":"always"}),
            json!({"action":"background_windows"}),
            json!({"action":"background","window_id":1,"operation":"tree","show_cursor":false}),
        ];
        let claimed = spec().parameters["properties"]["action"]["enum"].clone();
        let tested: Vec<_> = examples.iter().map(|args| args["action"].clone()).collect();
        assert_eq!(claimed, Value::Array(tested));
        for args in examples {
            let parsed = parse(args.clone()).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), args);
        }
    }

    #[test]
    fn live_actions_require_an_observation_and_cannot_mix_with_legacy_calls() {
        let mut args = json!({"action":"background","window_id":9,"operation":"tree","live":true});
        assert!(parse(args.clone()).unwrap().needs_review());
        args["frame_id"] = json!("frame-abc");
        assert!(parse(args.clone()).is_err());
        args["operation"] = json!("type");
        args["x"] = json!(10);
        args["y"] = json!(10);
        args["text"] = json!("hello");
        let action = parse(args.clone()).unwrap();
        assert!(action.needs_review());
        assert_eq!(
            serde_json::to_value(action).unwrap()["frame_id"],
            "frame-abc"
        );
        for invalid in ["", " ", "a/b", &"a".repeat(65)] {
            args["frame_id"] = json!(invalid);
            assert!(parse(args.clone()).is_err());
        }
        args["frame_id"] = json!("frame-abc");
        args["live"] = json!(false);
        assert!(parse(args.clone()).is_err());
        args["live"] = json!(true);
        args.as_object_mut().unwrap().remove("frame_id");
        assert!(parse(args).is_err());
    }

    #[test]
    fn ordered_clicks_require_review_and_a_live_frame() {
        let args = json!({"action":"background","window_id":7,"operation":"clicks","live":true,"frame_id":"f1","labels":["1","1","Add"]});
        let action = parse(args.clone()).unwrap();
        assert!(action.needs_review() && !action.local_navigation());
        assert!(live_spec().parameters["properties"].get("labels").is_none());
        for mode in ["always", "after_change"] {
            let mut observed = args.clone();
            observed["observe"] = json!(mode);
            let parsed = parse(observed.clone()).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap()["observe"], mode);
        }
        assert!(
            parse(
                json!({"action":"background","operation":"tree","window_id":7,"observe":"always"})
            )
            .is_err()
        );
        for (key, value) in [
            ("live", json!(false)),
            ("frame_id", json!("")),
            ("x", json!(1)),
            ("observe", json!("never")),
            ("label", json!("1")),
            ("operation", json!("tree")),
            ("labels", json!(["1"])),
            ("labels", json!(vec!["1"; 9])),
            ("labels", json!(["1", " "])),
            ("labels", json!(["1", "abc\n"])),
            ("labels", json!(["1", "é".repeat(129)])),
        ] {
            let mut bad = args.clone();
            bad[key] = value;
            assert!(parse(bad).is_err(), "{key}");
        }
    }

    #[test]
    fn background_operations_stay_flat_and_reviewed() {
        let examples = [
            json!({"operation":"tree"}),
            json!({"operation":"move","x":-1,"y":5}),
            json!({"operation":"click","x":1,"y":5,"label":"Show details"}),
            json!({"operation":"type","x":1,"y":5,"text":"Đà Nẵng"}),
            json!({"operation":"scroll","x":1,"y":5,"delta_y":-1500}),
            json!({"operation":"screenshot"}),
            json!({"operation":"cursor_position"}),
            json!({"operation":"clicks","labels":["1","1"],"live":true,"frame_id":"f1"}),
        ];
        let tested: Vec<_> = examples
            .iter()
            .map(|args| args["operation"].clone())
            .collect();
        assert_eq!(
            spec().parameters["properties"]["operation"]["enum"],
            Value::Array(tested)
        );
        for mut args in examples {
            args["action"] = json!("background");
            args["window_id"] = json!(42);
            let action = parse(args.clone()).unwrap();
            assert!(action.needs_review());
            args["show_cursor"] = json!(true);
            assert_eq!(serde_json::to_value(action).unwrap(), args);
        }
        assert!(Action::BackgroundWindows {}.needs_review());
    }

    #[test]
    fn canonical_actions_have_defaults_and_support_negative_display_origins() {
        let click = parse(json!({"action":"click","x":-1,"y":25})).unwrap();
        assert!(matches!(
            click,
            Action::Click {
                count: 1,
                button: Button::Left,
                ..
            }
        ));
        let key = parse(json!({"action":"key","key":"CMD+Shift+A"})).unwrap();
        assert_eq!(serde_json::to_value(key).unwrap()["key"], "cmd+shift+a");
    }
}

#[test]
fn realtime_requires_a_bound_request_and_live_frame_in_both_modes() {
    let mut args = json!({"action":"background","operation":"realtime","window_id":5,"frame_id":"current","text":"test request","live":true});
    for (key, value) in [
        ("labels", json!([])),
        ("labels", json!(["one"])),
        ("labels", Value::Null),
        ("labels", json!(vec!["one"; 9])),
        ("labels", json!(["one", " "])),
        ("label", json!("one")),
        ("x", json!(20)),
        ("observe", json!("always")),
        ("live", json!(false)),
    ] {
        let mut bad = args.clone();
        bad[key] = value;
        assert!(parse(bad).is_err(), "{key}");
    }
    for ordered in [false, true] {
        if ordered {
            args["labels"] = json!(["1", "2"]);
        }
        assert!(parse(args.clone()).is_ok_and(|a| a.needs_review() && !a.local_navigation()));
        for field in ["text", "frame_id", "live", "window_id"] {
            let mut bad = args.clone();
            bad.as_object_mut().unwrap().remove(field);
            assert!(parse(bad).is_err(), "{field}");
        }
    }
}
