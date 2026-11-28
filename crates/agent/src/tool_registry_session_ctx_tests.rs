use super::*;
use async_trait::async_trait;
use serde_json::{json, Value};

struct FakeTool {
    n: &'static str,
}
#[async_trait]
impl Tool for FakeTool {
    fn name(&self) -> &str {
        self.n
    }
    fn description(&self) -> &str {
        "fake"
    }
    fn parameters(&self) -> Value {
        json!({})
    }
    async fn execute(&self, _: Value) -> rushdino_common::Result<String> {
        Ok(String::new())
    }
}

#[test]
fn main_gets_only_the_basic_tools() {
    let pool: Vec<Arc<dyn Tool>> = ["bash", "read", "task", "message_agent"]
        .into_iter()
        .map(|n| Arc::new(FakeTool { n }) as Arc<dyn Tool>)
        .collect();
    let main = SessionToolContext::new(pool).for_main();
    let names: Vec<String> = main
        .active_definitions()
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(names, ["bash", "message_agent", "read"]);
}
