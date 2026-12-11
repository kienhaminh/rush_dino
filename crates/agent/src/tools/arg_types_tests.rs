use serde::Deserialize;
use serde_json::json;

use super::*;

#[derive(Deserialize)]
struct Args {
    #[serde(default, deserialize_with = "deserialize_names")]
    skills: Option<Vec<String>>,
    effort: Option<EffortArg>,
}

#[test]
fn names_come_as_an_array_or_a_comma_separated_string() {
    let list: Args = serde_json::from_value(json!({"skills": ["writing", " docs "]})).unwrap();
    assert_eq!(list.skills, Some(vec!["writing".into(), "docs".into()]));
    let text: Args = serde_json::from_value(json!({"skills": "writing, docs,"})).unwrap();
    assert_eq!(text.skills, Some(vec!["writing".into(), "docs".into()]));
    let cleared: Args = serde_json::from_value(json!({"skills": ""})).unwrap();
    assert_eq!(cleared.skills, Some(vec![]));
    let omitted: Args = serde_json::from_value(json!({})).unwrap();
    assert_eq!(omitted.skills, None);
}

#[test]
fn an_empty_effort_still_means_the_default() {
    let empty: Args = serde_json::from_value(json!({"effort": ""})).unwrap();
    assert_eq!(empty.effort.map(EffortArg::as_str), Some(""));
    let high: Args = serde_json::from_value(json!({"effort": "high"})).unwrap();
    assert_eq!(high.effort.map(EffortArg::as_str), Some("high"));
    assert!(serde_json::from_value::<Args>(json!({"effort": "extreme"})).is_err());
}
