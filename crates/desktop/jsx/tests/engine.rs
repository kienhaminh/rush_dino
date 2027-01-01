//! End-to-end behavior tests for the 100% pure-Rust Intelligent UI engine.

use rushdino_jsx::{ButtonStyle, ChartKind, UiAction, UiNode, UiProgram, UiState, UiTone, UiValue};

#[test]
fn compiles_and_renders_interactive_jsx_with_use_state_and_handlers() {
    let src = r#"
const [seats, setSeats] = useState(10);
const [annual, setAnnual] = useState(false);
const unitPrice = annual ? 16 : 20;
const total = seats * unitPrice;

<Stack>
  <Row>
    <Metric label="Monthly" value={`$${total}`} tone="accent" />
    <Metric label="Per seat" value={`$${unitPrice}`} />
  </Row>
  <Slider label="Seats" min={1} max={100} value={seats} onChange={setSeats} />
  <Toggle label="Annual billing" checked={annual} onChange={setAnnual} />
  <Button label="Add 5 seats" style="primary" onClick={() => setSeats(seats + 5)} />
</Stack>
"#;

    let program = UiProgram::compile(src, false);
    let mut state = UiState::default();
    let initial = program.render(&mut state);
    assert!(initial.issues.is_empty(), "issues: {:?}", initial.issues);
    assert_eq!(initial.nodes.len(), 1);

    let UiNode::Stack { children, .. } = &initial.nodes[0] else {
        panic!("expected Stack root");
    };
    let UiNode::Row {
        children: metrics, ..
    } = &children[0]
    else {
        panic!("expected Row");
    };
    assert_eq!(
        metrics[0],
        UiNode::Metric {
            label: "Monthly".to_owned(),
            value: "$200".to_owned(),
            delta: None,
            tone: UiTone::Accent,
        }
    );

    let UiNode::Slider {
        on_change: Some(slider_cb),
        value,
        ..
    } = &children[1]
    else {
        panic!("expected Slider with onChange");
    };
    assert_eq!(*value, 10.0);

    let UiNode::Toggle {
        on_change: Some(toggle_cb),
        checked,
        ..
    } = &children[2]
    else {
        panic!("expected Toggle with onChange");
    };
    assert!(!*checked);

    let UiNode::Button {
        on_click: Some(btn_cb),
        style,
        ..
    } = &children[3]
    else {
        panic!("expected Button with onClick");
    };
    assert_eq!(*style, ButtonStyle::Primary);

    // Move slider to 25 seats -> total updates to $500.
    let out = program.dispatch(&mut state, *slider_cb, UiValue::Number(25.0));
    assert!(out.changed);
    assert!(out.error.is_none());

    // Toggle annual billing -> unitPrice drops to $16 -> total is $400.
    let out = program.dispatch(&mut state, *toggle_cb, UiValue::Bool(true));
    assert!(out.changed);

    // Click "Add 5 seats" -> seats becomes 30 -> total is $480.
    let out = program.dispatch(&mut state, *btn_cb, UiValue::Null);
    assert!(out.changed);

    let updated = program.render(&mut state);
    let UiNode::Stack { children, .. } = &updated.nodes[0] else {
        panic!("expected Stack root");
    };
    let UiNode::Row {
        children: metrics, ..
    } = &children[0]
    else {
        panic!("expected Row");
    };
    assert_eq!(
        metrics[0],
        UiNode::Metric {
            label: "Monthly".to_owned(),
            value: "$480".to_owned(),
            delta: None,
            tone: UiTone::Accent,
        }
    );
}

#[test]
fn supports_array_filter_sort_map_reduce_and_conditional_rendering() {
    let src = r#"
const [maxPrice, setMaxPrice] = useState(50);
const items = [
  { name: "Pro", price: 80 },
  { name: "Starter", price: 20 },
  { name: "Team", price: 45 }
];
const visible = items
  .filter(x => x.price <= maxPrice)
  .sort((a, b) => a.price - b.price);
const sum = visible.reduce((acc, x) => acc + x.price, 0);

<Stack>
  <Metric label="Matching plans" value={visible.length} delta={`$${sum.toFixed(2)}`} />
  {visible.length === 0 && <Callout title="Empty" text="Raise the budget" tone="warning" />}
  {visible.map(item => (
    <Row>
      <Text>{item.name}</Text>
      <Badge label={`$${item.price}`} tone="success" />
    </Row>
  ))}
</Stack>
"#;

    let program = UiProgram::compile(src, false);
    let mut state = UiState::default();
    let rendered = program.render(&mut state);
    assert!(rendered.issues.is_empty(), "issues: {:?}", rendered.issues);

    let UiNode::Stack { children, .. } = &rendered.nodes[0] else {
        panic!("expected Stack");
    };
    // Metric + 2 rows (Starter $20, Team $45), Callout omitted because visible.length == 2.
    assert_eq!(children.len(), 3);
    assert_eq!(
        children[0],
        UiNode::Metric {
            label: "Matching plans".to_owned(),
            value: "2".to_owned(),
            delta: Some("$65.00".to_owned()),
            tone: UiTone::Neutral,
        }
    );
    let UiNode::Row { children: r1, .. } = &children[1] else {
        panic!("expected Row 1");
    };
    assert_eq!(
        r1[0],
        UiNode::Text {
            text: "Starter".to_owned(),
            muted: false,
            mono: false,
        }
    );
    let UiNode::Row { children: r2, .. } = &children[2] else {
        panic!("expected Row 2");
    };
    assert_eq!(
        r2[0],
        UiNode::Text {
            text: "Team".to_owned(),
            muted: false,
            mono: false,
        }
    );
}

#[test]
fn streaming_auto_closes_open_tags_and_preserves_hook_state_across_chunks() {
    let chunk1 = r#"
const [seats, setSeats] = useState(10);
<Stack>
  <Slider label="Seats" min={1} max={50} value={seats} onChange={setSeats} />
  <Metric label="Cost" value={`$${seats * 15}`} />
"#;
    let mut state = UiState::default();
    let p1 = UiProgram::compile(chunk1, true);
    let r1 = p1.render(&mut state);
    assert_eq!(r1.nodes.len(), 1);

    let UiNode::Stack { children, .. } = &r1.nodes[0] else {
        panic!("expected auto-closed Stack");
    };
    let UiNode::Slider {
        on_change: Some(cb),
        ..
    } = &children[0]
    else {
        panic!("expected Slider");
    };
    // User drags slider to 30 while the LLM is still streaming!
    p1.dispatch(&mut state, *cb, UiValue::Number(30.0));

    // More JSX streams in underneath; state must stay at 30.
    let chunk2 = format!(
        "{chunk1}  <Button label=\"Confirm\" onClick={{() => send(`Confirm ${{seats}} seats`)}} />\n</Stack>"
    );
    let p2 = UiProgram::compile(&chunk2, false);
    let r2 = p2.render(&mut state);
    let UiNode::Stack { children, .. } = &r2.nodes[0] else {
        panic!("expected Stack");
    };
    assert_eq!(children.len(), 3);
    assert_eq!(
        children[1],
        UiNode::Metric {
            label: "Cost".to_owned(),
            value: "$450".to_owned(),
            delta: None,
            tone: UiTone::Neutral,
        }
    );
    let UiNode::Button {
        on_click: Some(confirm_cb),
        ..
    } = &children[2]
    else {
        panic!("expected confirm button");
    };
    let outcome = p2.dispatch(&mut state, *confirm_cb, UiValue::Null);
    assert_eq!(
        outcome.actions,
        vec![UiAction::Send("Confirm 30 seats".to_owned())]
    );
}

#[test]
fn emits_host_actions_and_renders_charts_and_tables() {
    let src = r#"
<Stack>
  <Chart
    kind="line"
    title="Q3 Revenue"
    labels={["Jul", "Aug", "Sep"]}
    series={[
      { name: "Revenue", values: [1200, 1450, 1380], tone: "accent" },
      { name: "Cost", values: [800, 820, 900] }
    ]}
    prefix="$"
  />
  <Table
    columns={["Month", "Revenue"]}
    rows={[["Jul", "$1,200"], ["Aug", "$1,450"]]}
  />
  <Row>
    <Button label="Copy SQL" onClick={() => copy("SELECT * FROM sales")} />
    <Button label="Open Docs" onClick={() => open("https://docs.rushdino.app")} />
  </Row>
</Stack>
"#;
    let program = UiProgram::compile(src, false);
    let mut state = UiState::default();
    let rendered = program.render(&mut state);
    assert!(rendered.issues.is_empty(), "issues: {:?}", rendered.issues);

    let UiNode::Stack { children, .. } = &rendered.nodes[0] else {
        panic!("expected Stack");
    };
    let UiNode::Chart {
        kind,
        labels,
        series,
        prefix,
        ..
    } = &children[0]
    else {
        panic!("expected Chart");
    };
    assert_eq!(*kind, ChartKind::Line);
    assert_eq!(labels, &["Jul", "Aug", "Sep"]);
    assert_eq!(series.len(), 2);
    assert_eq!(series[0].tone, Some(UiTone::Accent));
    assert_eq!(prefix.as_deref(), Some("$"));

    let UiNode::Table { columns, rows } = &children[1] else {
        panic!("expected Table");
    };
    assert_eq!(columns, &["Month", "Revenue"]);
    assert_eq!(rows.len(), 2);

    let UiNode::Row { children: btns, .. } = &children[2] else {
        panic!("expected Row");
    };
    let UiNode::Button {
        on_click: Some(copy_cb),
        ..
    } = &btns[0]
    else {
        panic!("expected copy button");
    };
    let UiNode::Button {
        on_click: Some(open_cb),
        ..
    } = &btns[1]
    else {
        panic!("expected open button");
    };
    assert_eq!(
        program
            .dispatch(&mut state, *copy_cb, UiValue::Null)
            .actions,
        vec![UiAction::Copy("SELECT * FROM sales".to_owned())]
    );
    assert_eq!(
        program
            .dispatch(&mut state, *open_cb, UiValue::Null)
            .actions,
        vec![UiAction::Open("https://docs.rushdino.app".to_owned())]
    );
}

#[test]
fn step_limit_stops_runaway_recursion_safely_without_panicking() {
    let src = r#"
const boom = n => boom(n + 1);
<Stack>
  <Text>{boom(0)}</Text>
</Stack>
"#;
    let program = UiProgram::compile(src, false);
    let mut state = UiState::default();
    let rendered = program.render(&mut state);
    assert!(
        !rendered.issues.is_empty(),
        "runaway recursion must be reported as a step-limit issue"
    );
}
