use super::*;

fn args(value: serde_json::Value) -> BrowserArgs {
    serde_json::from_value(value).unwrap()
}

#[test]
fn maps_tool_arguments_to_browser_actions() {
    assert_eq!(
        to_action(args(
            serde_json::json!({"action": "open", "url": "example.com"})
        ))
        .unwrap(),
        BrowserAction::Open {
            url: "example.com".into(),
            screen: None,
        }
    );
    for private in [
        serde_json::json!({"action": "open", "url": "localhost:5173", "private": true}),
        serde_json::json!({"action": "open", "url": "localhost:5173", "width": 1440}),
    ] {
        assert_eq!(
            to_action(args(private)).unwrap(),
            BrowserAction::Open {
                url: "localhost:5173".into(),
                screen: Some(Screen::new(Some(1440), Some(900)).unwrap()),
            }
        );
    }
    assert_eq!(
        to_action(args(serde_json::json!({"action": "snapshot"}))).unwrap(),
        BrowserAction::Snapshot {
            interactive_only: true
        }
    );
    assert_eq!(
        to_action(args(
            serde_json::json!({"action": "uncheck", "target": "e4"})
        ))
        .unwrap(),
        BrowserAction::Check {
            target: "e4".into(),
            checked: false
        }
    );
    assert_eq!(
        to_action(args(serde_json::json!({"action": "fill", "target": "e2"}))).unwrap(),
        BrowserAction::Fill {
            target: "e2".into(),
            text: String::new()
        }
    );
    assert_eq!(
        to_action(args(
            serde_json::json!({"action": "scroll", "direction": "up", "pixels": 300})
        ))
        .unwrap(),
        BrowserAction::Scroll {
            direction: ScrollDirection::Up,
            pixels: Some(300)
        }
    );
}

#[test]
fn refuses_missing_or_wrong_arguments() {
    for bad in [
        serde_json::json!({"action": "open"}),
        serde_json::json!({"action": "click"}),
        serde_json::json!({"action": "type", "target": "e1"}),
        serde_json::json!({"action": "select", "target": "e1"}),
        serde_json::json!({"action": "scroll", "direction": "sideways"}),
    ] {
        assert!(to_action(args(bad.clone())).is_err(), "{bad}");
    }
    assert!(serde_json::from_value::<BrowserArgs>(serde_json::json!({
        "action": "eval",
    }))
    .is_err());
    assert!(serde_json::from_value::<BrowserArgs>(serde_json::json!({
        "action": "open", "url": "x", "script": "1"
    }))
    .is_err());
}

#[test]
fn browser_is_registered_as_server_core() {
    let dir = tempfile::tempdir().unwrap();
    let tool = BrowserTool::new(Arc::new(BrowserService::new(
        dir.path().to_path_buf(),
        rushdino_common::config::BrowserConfig::default(),
    )));
    let metadata = TypedTool::metadata(&tool);
    assert_eq!(metadata.source, rushdino_agent::ToolSource::ServerCore);
    assert_eq!(metadata.name, "browser");
}

#[test]
fn only_the_operators_own_chats_are_offered_the_browser() {
    let dir = tempfile::tempdir().unwrap();
    let tool = BrowserTool::new(Arc::new(BrowserService::new(
        dir.path().to_path_buf(),
        rushdino_common::config::BrowserConfig::default(),
    )));
    let desktop = ToolContext {
        actor_id: "main".to_owned(),
        conversation_id: Some("desktop".to_owned()),
        ..Default::default()
    };
    assert!(rushdino_agent::Tool::offered(&tool, &desktop));
    let background = ToolContext {
        turn: rushdino_agent::caller::Turn::Background,
        ..desktop.clone()
    };
    assert!(!rushdino_agent::Tool::offered(&tool, &background));
    let channel = ToolContext {
        conversation_id: Some("channel-vip".to_owned()),
        ..desktop
    };
    assert!(!rushdino_agent::Tool::offered(&tool, &channel));
}
