use serde_json::json;

use crate::{check, parse, parse_yaml, UiAction, UiNode, UiTone};

fn nodes(value: serde_json::Value) -> (Vec<UiNode>, Vec<String>) {
    let parsed = parse(&value).expect("a mapping parses");
    (parsed.spec.root_nodes(), parsed.issues)
}

#[test]
fn a_valid_spec_reads_whole_with_no_issues() {
    let parsed = parse_yaml(
        r#"
title: Weekly KPI
state:
  users: 10
blocks:
  - type: card
    title: Revenue
    tone: accent
    children:
      - type: kpi
        label: Revenue
        expr: users * 25
        prefix: "$"
  - type: tabs
    tabs:
      - label: Chart
        children:
          - type: chart
            labels: [Q1, Q2]
            series: [{ name: Rev, values: [1, 2] }]
"#,
    )
    .expect("YAML parses");
    assert!(parsed.issues.is_empty(), "{:?}", parsed.issues);
    assert_eq!(parsed.spec.title.as_deref(), Some("Weekly KPI"));
    let [UiNode::Card { tone, children, .. }, UiNode::Tabs { tabs, .. }] =
        parsed.spec.blocks.as_slice()
    else {
        panic!("{:?}", parsed.spec.blocks);
    };
    assert_eq!(*tone, UiTone::Accent);
    assert!(matches!(children.as_slice(), [UiNode::Kpi { .. }]));
    assert!(matches!(
        tabs[0].children.as_slice(),
        [UiNode::Chart { .. }]
    ));
}

#[test]
fn an_unknown_tone_falls_back_and_common_aliases_are_understood() {
    let (nodes, issues) = nodes(json!({ "blocks": [
        { "type": "badge", "label": "Late", "tone": "Warning" },
        { "type": "badge", "label": "Odd", "tone": "sparkly" },
    ]}));
    let [UiNode::Badge { tone: alias, .. }, UiNode::Badge { tone: unknown, .. }] = nodes.as_slice()
    else {
        panic!("{nodes:?}");
    };
    assert_eq!(*alias, UiTone::Attention);
    assert_eq!(*unknown, UiTone::Neutral);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].starts_with("blocks[1] (badge): unknown variant `sparkly`"));
    assert!(issues[0].contains("the default is used"), "{issues:?}");
}

#[test]
fn a_bad_node_costs_only_itself() {
    let (nodes, issues) = nodes(json!({ "blocks": [
        { "type": "text", "text": "Kept" },
        { "type": "image", "url": "x.png" },
        { "type": "slider", "state_key": "seats", "min": 1 },
        "not a node",
        { "type": "stack", "children": [
            { "type": "kpi", "value": 3 },
            { "type": "divider" },
        ]},
    ]}));
    assert!(matches!(nodes[0], UiNode::Text { .. }));
    assert!(matches!(nodes[1], UiNode::Unavailable));
    assert!(matches!(nodes[2], UiNode::Unavailable));
    assert!(matches!(nodes[3], UiNode::Unavailable));
    let UiNode::Stack { children, .. } = &nodes[4] else {
        panic!("{nodes:?}");
    };
    assert!(matches!(
        children.as_slice(),
        [UiNode::Unavailable, UiNode::Divider]
    ));
    assert_eq!(issues.len(), 4, "{issues:?}");
    assert!(issues[0].starts_with("blocks[1] (image): unknown variant `image`"));
    assert!(
        !issues[0].contains("unavailable"),
        "the placeholder is not a node type"
    );
    assert!(issues[1].starts_with("blocks[2] (slider): missing field `max`"));
    assert!(issues[2].starts_with("blocks[3]: a node must be a mapping"));
    assert!(issues[3].starts_with("blocks[4] (stack).children[0] (kpi): missing field `label`"));
}

#[test]
fn scalars_are_taken_as_text_and_numeric_strings_as_numbers() {
    let (nodes, issues) = nodes(json!({ "blocks": [
        { "type": "chart", "labels": [2024, 2025], "height": "160",
          "series": [{ "name": 7, "values": ["12", 19, "n/a"] }] },
        { "type": "grid", "columns": "2", "gap": "eight", "children": [] },
    ]}));
    let UiNode::Chart {
        labels,
        series,
        height,
        ..
    } = &nodes[0]
    else {
        panic!("{nodes:?}");
    };
    assert_eq!(labels, &["2024", "2025"]);
    assert_eq!(*height, Some(160.0));
    assert_eq!(series[0].name, "7");
    assert_eq!(series[0].values, [12.0, 19.0, 0.0]);
    let UiNode::Grid { columns, gap, .. } = &nodes[1] else {
        panic!("{nodes:?}");
    };
    assert_eq!((*columns, *gap), (Some(2), None));
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(issues[0].contains("\"n/a\"; counted as 0"), "{issues:?}");
    assert!(issues[1].starts_with("blocks[1] (grid): expected a number, got \"eight\""));
}

#[test]
fn bad_state_entries_and_root_fields_are_left_out() {
    let parsed = parse(&json!({
        "title": ["not", "text"],
        "state": { "seats": 5, "list": [1, 2] },
        "body": [{ "type": "divider" }],
    }))
    .expect("parses");
    assert_eq!(parsed.spec.title, None);
    assert_eq!(parsed.spec.state.len(), 1);
    assert_eq!(
        parsed.spec.blocks.len(),
        1,
        "a body list reads as the blocks"
    );
    assert_eq!(parsed.issues.len(), 2, "{:?}", parsed.issues);
    assert!(parse(&json!([1, 2])).is_err());
}

#[test]
fn limits_cut_what_is_too_deep_or_too_many() {
    let mut deep = json!({ "type": "divider" });
    for _ in 0..14 {
        deep = json!({ "type": "stack", "children": [deep] });
    }
    let (_, issues) = nodes(json!({ "blocks": [deep] }));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(
        issues[0].contains("nested deeper than 12 levels"),
        "{issues:?}"
    );

    let many: Vec<_> = (0..160).map(|_| json!({ "type": "divider" })).collect();
    let (nodes, issues) = nodes(json!({ "blocks": many }));
    assert_eq!(nodes.len(), 150);
    assert_eq!(issues.len(), 1, "{issues:?}");
}

#[test]
fn check_reports_every_issue_and_the_rules_parse_cannot_see() {
    assert!(check(&json!({ "blocks": [{ "type": "divider" }] })).is_empty());
    assert_eq!(
        check(&json!({})),
        ["spec must provide `blocks`, `children`, or a `body` node"]
    );
    for (bad, expected) in [
        (
            json!({ "type": "slider", "state_key": "x", "min": 50, "max": 10 }),
            "`min` must be less than `max`",
        ),
        (
            json!({ "type": "button", "label": "Run", "action": "" }),
            "`label` and `action` must not be empty",
        ),
        (
            json!({ "type": "diagram" }),
            "needs either a Mermaid `source`",
        ),
        (
            json!({ "type": "chart", "labels": ["Q1"], "series": [] }),
            "`series` must not be empty",
        ),
        (json!({ "type": "grid", "columns": 6 }), "between 1 and 4"),
        (
            json!({ "type": "kpi", "label": "Users" }),
            "either `value` or `expr`",
        ),
        (
            json!({ "type": "card", "tone": "loud" }),
            "unknown variant `loud`",
        ),
    ] {
        let issues = check(&json!({ "blocks": [{ "type": "stack", "children": [bad] }] }));
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(
            issues[0].starts_with("blocks[0] (stack).children[0] ("),
            "{issues:?}"
        );
        assert!(issues[0].contains(expected), "{issues:?}");
    }
}

#[test]
fn tone_names_include_the_aliases_the_diagrams_use() {
    for (name, tone) in [
        ("info", UiTone::Accent),
        ("OK", UiTone::Success),
        ("warn", UiTone::Attention),
        ("critical", UiTone::Danger),
        ("pending", UiTone::Muted),
        ("neutral", UiTone::Neutral),
    ] {
        assert_eq!(UiTone::from_name(name), Some(tone), "{name}");
    }
    assert_eq!(UiTone::from_name("sparkly"), None);
}

#[test]
fn check_names_expressions_that_would_show_a_dash() {
    let spec = json!({
        "state": { "price": 20 },
        "blocks": [
            { "type": "slider", "state_key": "seats", "label": "Seats", "min": 1, "max": 50 },
            { "type": "kpi", "label": "Cost for {{seats}}", "expr": "seats * price" },
            { "type": "card", "title": "{{seats * prce}} total", "children": [
                { "type": "button", "label": "Buy", "action": "Buy {{seats}} at {{price *}}" },
            ]},
        ],
    });
    let issues = check(&spec);
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(
        issues[0].starts_with("blocks[2] (card): expression `seats * prce` uses `prce`"),
        "{issues:?}"
    );
    assert!(
        issues[1].starts_with("blocks[2] (card).children[0] (button): expression `price *`"),
        "{issues:?}"
    );
}

#[test]
fn a_button_action_is_text_to_send_or_names_send_copy_or_open() {
    let (nodes, issues) = nodes(json!({ "blocks": [
        { "type": "button", "label": "Apply", "action": "Apply 12 seats" },
        { "type": "button", "label": "Copy", "action": { "copy": "cargo test" } },
        { "type": "button", "label": "Docs", "action": { "Open": "https://docs.rushdino.app" } },
        { "type": "button", "label": "Two", "action": { "send": "a", "copy": "b" } },
        { "type": "button", "label": "None", "action": { "run": "rm -rf" } },
    ]}));
    let actions: Vec<Option<UiAction>> = nodes
        .iter()
        .map(|node| match node {
            UiNode::Button { action, .. } => Some(action.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        actions,
        [
            Some(UiAction::Send("Apply 12 seats".into())),
            Some(UiAction::Copy("cargo test".into())),
            Some(UiAction::Open("https://docs.rushdino.app".into())),
            None,
            None,
        ]
    );
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(issues[0].starts_with("blocks[3] (button)"), "{issues:?}");
}

#[test]
fn check_refuses_a_button_that_opens_anything_but_a_page_or_a_space_file() {
    let issues = check(&json!({ "blocks": [
        { "type": "button", "label": "Page", "action": { "open": "https://example.com/a" } },
        { "type": "button", "label": "File", "action": { "open": "rushdino://space/s1/notes%2Fplan.md" } },
        { "type": "button", "label": "App", "action": { "open": "file:///Applications/Calculator.app" } },
        { "type": "button", "label": "Out", "action": { "open": "rushdino://space/s1/..%2Fsecret" } },
    ]}));
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(
        issues[0].starts_with("blocks[2] (button): `open` takes"),
        "{issues:?}"
    );
    assert!(issues[1].starts_with("blocks[3] (button)"), "{issues:?}");
}

#[test]
fn check_wants_a_data_file_to_be_a_space_csv_or_json_and_not_mixed_with_inline_rows() {
    let issues = check(&json!({ "blocks": [
        { "type": "table", "file": "rushdino://space/s1/sales.csv", "columns": ["Month"] },
        { "type": "chart", "file": "rushdino://space/s1/data%2Fsales.json", "x": "month",
          "series": [{ "column": "revenue" }] },
        { "type": "table", "file": "rushdino://space/s1/notes.md" },
        { "type": "table", "file": "/Users/me/sales.csv" },
        { "type": "table", "file": "rushdino://space/s1/sales.csv", "rows": [["Jan"]] },
        { "type": "chart", "file": "rushdino://space/s1/sales.csv", "labels": ["Jan"] },
        { "type": "chart", "labels": ["Jan"], "series": [{ "name": "A", "values": [1] }], "x": "month" },
    ]}));
    let at: Vec<&str> = issues
        .iter()
        .map(|issue| issue.split(':').next().unwrap_or(""))
        .collect();
    assert_eq!(
        at,
        [
            "blocks[2] (table)",
            "blocks[3] (table)",
            "blocks[4] (table)",
            "blocks[5] (chart)",
            "blocks[6] (chart)",
        ],
        "{issues:?}"
    );
    assert!(issues[0].contains(".csv or .json"), "{issues:?}");
    assert!(issues[1].contains("Space file link"), "{issues:?}");
}
