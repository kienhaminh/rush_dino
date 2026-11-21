use std::sync::Arc;

use async_trait::async_trait;
use rushdino_agent::{Tool, ToolRegistry};
use rushdino_common::{db, AppError};
use rushdino_space::{Space, SpaceMigration, SpaceReader};
use serde_json::{json, Value};

use super::SpaceHost;

struct CountNotes {
    name: &'static str,
    reader: SpaceReader,
}

#[async_trait]
impl Tool for CountNotes {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        "Count notes"
    }
    fn parameters(&self) -> Value {
        json!({ "type": "object", "properties": {} })
    }
    async fn execute(&self, _args: Value) -> rushdino_common::Result<String> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notes_items")
            .fetch_one(self.reader.pool())
            .await?;
        Ok(count.to_string())
    }
}

static MIGRATIONS: [SpaceMigration; 1] = [SpaceMigration {
    version: 1,
    description: "items",
    sql: "CREATE TABLE notes_items (body TEXT); INSERT INTO notes_items VALUES ('a'), ('b');",
}];

struct Notes {
    id: &'static str,
    tools: &'static [&'static str],
}

impl Space for Notes {
    fn id(&self) -> &'static str {
        self.id
    }
    fn description(&self) -> &'static str {
        "notes"
    }
    fn migrations(&self) -> &'static [SpaceMigration] {
        &MIGRATIONS
    }
    fn main_tools(&self, reader: SpaceReader) -> Vec<Arc<dyn Tool>> {
        self.tools
            .iter()
            .copied()
            .map(|name| {
                Arc::new(CountNotes {
                    name,
                    reader: reader.clone(),
                }) as Arc<dyn Tool>
            })
            .collect()
    }
}

async fn host(space: Notes) -> (tempfile::TempDir, SpaceHost) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.db");
    let pool = db::open_and_migrate(&path).await.unwrap();
    let host = SpaceHost::new(pool, &path, vec![Arc::new(space)])
        .await
        .unwrap();
    (dir, host)
}

fn names(registry: &ToolRegistry) -> Vec<String> {
    let mut names: Vec<String> = registry
        .enabled_external_tools()
        .iter()
        .map(|tool| tool.name().to_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn switching_a_space_on_and_off_adds_and_removes_mains_functions() {
    let (_dir, host) = host(Notes {
        id: "notes",
        tools: &["notes_count"],
    })
    .await;
    let registry = ToolRegistry::new();

<<<<<<< HEAD
    host.switch(&["notes".to_owned()], Some(&registry)).await;
=======
    host.apply(&["notes".to_owned()]).await;
    host.register_into(&registry);
>>>>>>> 76d808a12ecd79325d8a9eaf424342ff78db9951
    assert_eq!(names(&registry), ["notes_count"]);
    let tool = registry.enabled_external_tools().pop().unwrap();
    assert_eq!(
        tool.execute(json!({})).await.unwrap(),
        "2",
        "reads the Space's own table"
    );

    registry.retain_external(&[]);
    assert_eq!(
        names(&registry),
        ["notes_count"],
        "an MCP reconcile keeps Space functions"
    );
    assert!(matches!(
        host.uninstall("notes").await,
        Err(AppError::Refused {
            code: "space_enabled",
            ..
        })
    ));

<<<<<<< HEAD
    host.switch(&[], Some(&registry)).await;
=======
    host.apply(&[]).await;
    host.register_into(&registry);
>>>>>>> 76d808a12ecd79325d8a9eaf424342ff78db9951
    assert!(names(&registry).is_empty());
    let view = host.status().await.unwrap();
    assert!(view[0].installed && !view[0].enabled, "off keeps the data");
    host.uninstall("notes").await.unwrap();
    assert!(!host.status().await.unwrap()[0].installed);
}

#[tokio::test]
<<<<<<< HEAD
async fn a_space_whose_functions_break_the_rules_stays_off_and_says_why() {
    const EIGHT: [&str; 8] = [
        "notes_a", "notes_b", "notes_c", "notes_d", "notes_e", "notes_f", "notes_g", "notes_h",
    ];
    const NINE: [&str; 9] = [
        "notes_a", "notes_b", "notes_c", "notes_d", "notes_e", "notes_f", "notes_g", "notes_h",
        "notes_i",
    ];
    for (label, tools, on) in [
        ("exactly eight", &EIGHT[..], true),
        ("unprefixed name", &["count"][..], false),
        ("more than eight", &NINE[..], false),
    ] {
        let (_dir, host) = host(Notes { id: "notes", tools }).await;
        let registry = ToolRegistry::new();
        host.switch(&["notes".to_owned()], Some(&registry)).await;
        assert_eq!(names(&registry).len(), if on { 8 } else { 0 }, "{label}");
        let view = &host.status().await.unwrap()[0];
        assert_eq!(view.enabled, on, "{label}");
        assert_eq!(view.error.is_some(), !on, "{label}: {:?}", view.error);
    }
}

#[tokio::test]
async fn a_space_this_build_does_not_list_is_reported_not_fatal() {
    let (_dir, host) = host(Notes {
        id: "notes",
        tools: &["notes_count"],
    })
    .await;
    let registry = ToolRegistry::new();
    host.switch(&["ghost".to_owned(), "notes".to_owned()], Some(&registry))
        .await;
    assert_eq!(names(&registry), ["notes_count"]);
}
=======
async fn a_space_whose_functions_break_the_rules_stays_off() {
    for (label, tools) in [
        ("unprefixed name", &["count"][..]),
        (
            "more than eight",
            &[
                "notes_a", "notes_b", "notes_c", "notes_d", "notes_e", "notes_f", "notes_g",
                "notes_h", "notes_i",
            ][..],
        ),
    ] {
        let (_dir, host) = host(Notes { id: "notes", tools }).await;
        let registry = ToolRegistry::new();
        host.apply(&["notes".to_owned()]).await;
        host.register_into(&registry);
        assert!(names(&registry).is_empty(), "{label}");
        assert!(!host.status().await.unwrap()[0].enabled, "{label}");
    }
}
>>>>>>> 76d808a12ecd79325d8a9eaf424342ff78db9951
