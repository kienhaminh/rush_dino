use serde_json::{json, Value};

use super::*;

fn ui_blocks(reply: &CompiledReply) -> Vec<&UiBlock> {
    reply
        .segments
        .iter()
        .filter_map(|segment| match segment {
            UiSegment::Ui(block) => Some(block),
            UiSegment::Markdown(_) => None,
        })
        .collect()
}

fn codes(reply: &CompiledReply) -> Vec<&'static str> {
    reply.diagnostics.iter().map(|d| d.code).collect()
}

fn element(component: &str, props: Value, children: Value) -> UiNode {
    serde_json::from_value(json!({
        "kind": "element",
        "component": component,
        "props": props,
        "children": children,
    }))
    .unwrap()
}

fn eval(source: &str) -> Value {
    evaluate(&parse_expression(source).unwrap(), &Scope::new())
}

#[test]
fn plain_markdown_is_not_compiled() {
    assert!(compile("Just **text**.\n\n- a\n- b").is_none());
    assert!(compile("```jsx\n<Metric label=\"a\" value={1} />\n```").is_none());
    assert!(compile("~~~\n<Text>hi</Text>\n~~~").is_none());
    assert!(compile("<Foo bar=\"x\" />\n<div>html</div>").is_none());
    assert!(compile("Use <Metric> when counting.").is_none());
}

#[test]
fn prose_and_components_alternate() {
    let reply = compile(
        "Here is the plan.\n\n<Metric label=\"Seats\" value={8} />\n<Badge tone=\"success\">ok</Badge>\n\nThat is all.",
    )
    .unwrap();
    assert_eq!(reply.segments.len(), 3);
    assert_eq!(
        reply.segments[0],
        UiSegment::Markdown("Here is the plan.".to_owned())
    );
    assert_eq!(
        reply.segments[2],
        UiSegment::Markdown("That is all.".to_owned())
    );
    let block = ui_blocks(&reply)[0];
    assert_eq!(block.version, UI_VERSION);
    assert_eq!(
        block.nodes,
        vec![
            element(
                "Metric",
                json!({"label": {"op": "lit", "value": "Seats"}, "value": {"op": "lit", "value": 8}}),
                json!([])
            ),
            element(
                "Badge",
                json!({"tone": {"op": "lit", "value": "success"}}),
                json!([{"kind": "text", "parts": [{"op": "lit", "value": "ok"}]}])
            ),
        ]
    );
    assert_eq!(block.fallback_text, "Seats: 8\nok");
    assert!(reply.diagnostics.is_empty());
}

#[test]
fn unclosed_elements_close_at_the_end() {
    let reply = compile("<Stack gap={2}>\n  <Text>Hello\n").unwrap();
    let block = ui_blocks(&reply)[0];
    assert_eq!(
        block.nodes,
        vec![element(
            "Stack",
            json!({"gap": {"op": "lit", "value": 2}}),
            json!([{"kind": "element", "component": "Text", "children": [{"kind": "text", "parts": [{"op": "lit", "value": "Hello"}]}]}]),
        )]
    );
    assert!(codes(&reply).contains(&"unclosed"));
}

#[test]
fn a_tag_cut_off_mid_attributes_closes_itself() {
    let reply = compile("<Metric label=\"Seats\" value={8}").unwrap();
    assert_eq!(ui_blocks(&reply)[0].fallback_text, "Seats: 8");
    assert!(codes(&reply).contains(&"unclosed"));
}

#[test]
fn a_closing_tag_for_an_ancestor_closes_the_open_child() {
    let reply = compile("<Section title=\"A\"><Text>one</Section>\nafter").unwrap();
    let block = ui_blocks(&reply)[0];
    assert_eq!(block.fallback_text, "A\none");
    assert_eq!(reply.segments[1], UiSegment::Markdown("after".to_owned()));
}

#[test]
fn invalid_props_and_components_are_dropped_with_diagnostics() {
    let reply = compile(
        "<Stack direction=\"diagonal\" color=\"red\" gap={3}>\n<Marquee>x</Marquee>\n<Text tone=\"success\">kept</Text>\n</Stack>",
    )
    .unwrap();
    let block = ui_blocks(&reply)[0];
    assert_eq!(
        block.nodes,
        vec![element(
            "Stack",
            json!({"gap": {"op": "lit", "value": 3}}),
            json!([{"kind": "element", "component": "Text", "props": {"tone": {"op": "lit", "value": "success"}}, "children": [{"kind": "text", "parts": [{"op": "lit", "value": "kept"}]}]}]),
        )]
    );
    let codes = codes(&reply);
    assert!(codes.contains(&"invalid_literal"));
    assert!(codes.contains(&"unknown_prop"));
    assert!(codes.contains(&"unknown_component"));
}

#[test]
fn a_component_missing_a_required_prop_is_dropped() {
    let reply = compile("<Metric label=\"No value\" />\n<Text>left</Text>").unwrap();
    assert_eq!(ui_blocks(&reply)[0].nodes.len(), 1);
    assert!(codes(&reply).contains(&"missing_prop"));
}

#[test]
fn inputs_need_declared_state_and_unknown_names_become_null() {
    let reply = compile(
        "<State name=\"seats\" value={8} />\n<Slider bind=\"seats\" />\n<Slider bind=\"ghost\" />\n<Text>{missing} and {nope(1)}</Text>",
    )
    .unwrap();
    let block = ui_blocks(&reply)[0];
    assert_eq!(block.nodes.len(), 3);
    let codes = codes(&reply);
    assert!(codes.contains(&"unknown_state"));
    assert!(codes.contains(&"unknown_name"));
    assert!(codes.contains(&"unknown_function"));
}

#[test]
fn state_and_let_drive_the_fallback_across_blocks() {
    let reply = compile(
        "<State name=\"seats\" value={8} />\n<Let name=\"price\" value={seats * 29} />\n\nDrag to change.\n\n<Slider bind=\"seats\" label=\"Seats\" min={1} max={50} />\n<Metric label=\"Monthly\" value={\"$\" + format(price)} hint={seats + \" seats\"} />",
    )
    .unwrap();
    let blocks = ui_blocks(&reply);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].fallback_text, "");
    assert_eq!(blocks[1].fallback_text, "Seats: 8\nMonthly: $232 (8 seats)");
}

#[test]
fn duplicate_names_keep_the_first_declaration() {
    let reply =
        compile("<State name=\"a\" value={1} />\n<Let name=\"a\" value={2} />\n<Text>{a}</Text>")
            .unwrap();
    assert_eq!(ui_blocks(&reply)[0].fallback_text, "1");
    assert!(codes(&reply).contains(&"duplicate_name"));
}

#[test]
fn text_follows_jsx_whitespace_rules() {
    let reply =
        compile("<State name=\"n\" value={3} />\n<Text>\n  Total {n}\n  tasks\n</Text>").unwrap();
    assert_eq!(ui_blocks(&reply)[0].fallback_text, "Total 3 tasks");
}

#[test]
fn text_after_the_last_tag_on_a_line_returns_to_markdown() {
    let reply = compile("<Badge>new</Badge> **then prose**").unwrap();
    assert_eq!(reply.segments.len(), 2);
    assert_eq!(
        reply.segments[1],
        UiSegment::Markdown(" **then prose**".to_owned())
    );
}

#[test]
fn text_children_drop_components_and_leaves_drop_children() {
    let reply = compile("<Text>a <Badge>b</Badge> c</Text>\n<Divider>x</Divider>").unwrap();
    assert_eq!(ui_blocks(&reply)[0].fallback_text, "a  c");
    assert_eq!(
        codes(&reply)
            .iter()
            .filter(|code| **code == "invalid_child")
            .count(),
        2
    );
}

#[test]
fn attributes_accept_strings_flags_and_expressions() {
    let reply = compile(
        "<State name=\"on\" value={true} />\n<Toggle bind='on' label=\"It's \\\"on\\\" &amp; ready\" />\n<List items={[\"a\", 'b']} ordered />",
    )
    .unwrap();
    assert_eq!(
        ui_blocks(&reply)[0].fallback_text,
        "It's \"on\" & ready: on\n1. a\n2. b"
    );
}

#[test]
fn a_bad_expression_drops_only_its_prop() {
    let reply = compile("<Metric label=\"x\" value={1 +} hint=\"kept\" />").unwrap();
    assert!(ui_blocks(&reply).is_empty() || ui_blocks(&reply)[0].nodes.is_empty());
    assert!(codes(&reply).contains(&"invalid_expression"));
    assert!(codes(&reply).contains(&"missing_prop"));
}

#[test]
fn expression_depth_is_bounded() {
    let deep = format!("{}1{}", "(".repeat(40), ")".repeat(40));
    assert!(parse_expression(&deep).is_err());
    let wide = format!("[{}]", vec!["1"; MAX_UI_LITERAL_ITEMS + 1].join(","));
    assert!(parse_expression(&wide).is_err());
    assert!(parse_expression(&format!("{}1", "-".repeat(40))).is_err());
}

#[test]
fn element_depth_and_node_count_are_bounded() {
    let deep = format!(
        "{}<Text>x</Text>{}",
        "<Stack>".repeat(MAX_UI_ELEMENT_DEPTH + 2),
        "</Stack>".repeat(MAX_UI_ELEMENT_DEPTH + 2)
    );
    let reply = compile(&deep).unwrap();
    assert!(codes(&reply).contains(&"limit"));
    let many = "<Divider />\n".repeat(MAX_UI_NODES + 5);
    let reply = compile(&many).unwrap();
    assert_eq!(ui_blocks(&reply)[0].nodes.len(), MAX_UI_NODES);
}

/// Shared with `web/src/features/inline-ui/evaluate.test.mjs`, which evaluates each `expr`.
const PARITY_CASES: &str = include_str!("inline_ui/parity_cases.json");

#[test]
fn expressions_follow_the_documented_semantics() {
    let mut cases: Vec<Value> = serde_json::from_str(PARITY_CASES).unwrap();
    let write = std::env::var_os("RUSHDINO_WRITE_PARITY").is_some();
    for case in &mut cases {
        let source = case["source"].as_str().unwrap().to_owned();
        let expr = serde_json::to_value(parse_expression(&source).unwrap()).unwrap();
        if write {
            case["expr"] = expr;
        } else {
            assert_eq!(
                case["expr"], expr,
                "{source}: refresh with RUSHDINO_WRITE_PARITY=1"
            );
        }
        assert_eq!(eval(&source), case["expected"], "{source}");
    }
    if write {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/inline_ui/parity_cases.json"
        );
        std::fs::write(path, serde_json::to_string_pretty(&cases).unwrap() + "\n").unwrap();
    }
}

#[test]
fn display_strings_match_the_client() {
    assert_eq!(display_string(&json!(3.0)), "3");
    assert_eq!(display_string(&json!(null)), "");
    assert_eq!(display_string(&json!([1, "a"])), "1, a");
    assert_eq!(display_string(&json!(false)), "false");
}

#[test]
fn charts_tables_and_choices_have_readable_fallbacks() {
    let reply = compile(concat!(
        "<State name=\"plan\" value=\"Pro\" />\n",
        "<BarChart title=\"Failures\" data={[{label: \"verify\", value: 2}, {label: \"build\", value: 1}]} />\n",
        "<LineChart data={[{day: \"Mon\", a: 1, b: 2}]} x=\"day\" y={[\"a\", \"b\"]} />\n",
        "<PieChart data={[{label: \"Done\", value: 3}]} />\n",
        "<Table columns={[{key: \"n\", label: \"Name\"}, \"status\"]} rows={[{n: \"Guide\", status: \"failed\"}, [\"Index\", \"running\"]]} />\n",
        "<Select bind=\"plan\" label=\"Plan\" options={[\"Free\", {label: \"Pro\", value: \"pro\"}]} />\n",
        "<Progress value={3} max={6} />\n",
        "<SendButton label=\"Go\" message={\"Use \" + plan} />\n",
    ))
    .unwrap();
    assert_eq!(
        ui_blocks(&reply)[0].fallback_text,
        [
            "Failures",
            "verify: 2",
            "build: 1",
            "Mon: a 1, b 2",
            "Done: 3",
            "Name | status",
            "Guide | failed",
            "Index | running",
            "Plan (Free, Pro)",
            "Progress: 3 / 6",
        ]
        .join("\n")
    );
}

#[test]
fn compiled_blocks_round_trip_as_json() {
    let reply = compile("<State name=\"x\" value={{a: [1, \"b\"]}} />\n<Text>{x.a[0] > 0 ? \"yes\" : \"no\"}</Text>").unwrap();
    let block = ui_blocks(&reply)[0].clone();
    let encoded = serde_json::to_value(&block).unwrap();
    assert_eq!(encoded["fallbackText"], "yes");
    assert_eq!(encoded["nodes"][1]["children"][0]["parts"][0]["op"], "cond");
    let decoded: UiBlock = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded, block);
}

#[test]
fn every_component_is_listed() {
    let names = component_names().collect::<Vec<_>>();
    assert_eq!(names.len(), 23);
    assert!(names.contains(&"SendButton"));
}
