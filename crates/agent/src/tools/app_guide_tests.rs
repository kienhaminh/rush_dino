use super::*;

async fn guide(screen: Option<&str>) -> Result<Value> {
    AppGuideTool
        .call(
            &ToolContext::default(),
            AppGuideArgs {
                screen: screen.map(str::to_owned),
            },
        )
        .await
}

#[tokio::test]
async fn without_a_screen_it_lists_every_screen() {
    let list = guide(None).await.unwrap();
    let screens = list["screens"].as_array().unwrap();
    assert_eq!(screens.len(), SCREENS.len());
    for (row, screen) in screens.iter().zip(SCREENS) {
        assert_eq!(row["id"], screen.id);
        assert_eq!(row["name"], screen.name);
        assert!(!row["where"].as_str().unwrap().is_empty());
        assert!(row.get("docs").is_none(), "the list stays short");
    }
    assert_eq!(guide(Some("  ")).await.unwrap(), list);
}

#[tokio::test]
async fn finds_a_screen_by_id_or_by_the_name_the_user_sees() {
    for (asked, id) in [
        ("groups", "groups"),
        ("Groups", "groups"),
        ("Settings › Providers", "providers"),
        ("providers", "providers"),
        ("Settings > MCP servers", "mcp_servers"),
        ("mcp servers", "mcp_servers"),
    ] {
        assert_eq!(guide(Some(asked)).await.unwrap()["id"], id, "{asked}");
    }
}

#[tokio::test]
async fn a_screen_brings_its_docs_and_the_tools_that_do_its_work() {
    let groups = guide(Some("groups")).await.unwrap();
    let docs = groups["docs"].as_array().unwrap();
    assert!(!docs.is_empty());
    for part in docs {
        assert!(part["source"].as_str().unwrap().contains(".md"), "{part}");
        assert!(!part["text"].as_str().unwrap().trim().is_empty());
    }
    let tools: Vec<&str> = groups["bot_tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool.as_str().unwrap())
        .collect();
    assert!(tools.contains(&"group_chat"), "{tools:?}");
}

#[tokio::test]
async fn an_unknown_screen_names_the_ones_that_exist() {
    let err = guide(Some("Spreadsheet")).await.unwrap_err().to_string();
    assert!(err.contains("No screen `Spreadsheet`"), "{err}");
    assert!(err.contains("groups") && err.contains("providers"), "{err}");
}

#[test]
fn outside_chats_are_not_offered_the_guide() {
    assert!(AppGuideTool.offered(&ToolContext::default()));
    let receipt = ToolContext {
        channel_receipt_id: Some("receipt".into()),
        ..ToolContext::default()
    };
    assert!(!AppGuideTool.offered(&receipt));
    let group = ToolContext {
        channel_group: true,
        ..ToolContext::default()
    };
    assert!(!AppGuideTool.offered(&group));
}
