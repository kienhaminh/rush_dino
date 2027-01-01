---
name: interactive-ui
description: Emit native interactive UI cards, calculators, dashboards, charts, tables, and live controls in RushDino Desktop chat using fenced `ui` JSX blocks.
metadata:
  category: ui
  tags: interactive ui, jsx ui, dashboard, chart, calculator, kpi, table, card, slider, toggle, tabs
---

# Interactive UI (` ```ui `)

RushDino Desktop renders fenced ```` ```ui ```` (or ```` ```jsx live ````) blocks natively in GPUI using a 100% pure-Rust streaming JSX + `useState` engine. Plain ```` ```jsx ```` stays a syntax-highlighted code block.

## When to emit `ui`

- **Use prose / Markdown** for short answers, simple reference tables, checklists, and callouts.
- **Use ```` ```mermaid ````** for architecture, sequence, state, ER, or timeline diagrams.
- **Use ```` ```ui ````** when live controls (calculators, simulators, filters, tabs, toggles), KPI dashboards, or charts help the user explore values directly. Do not repeat all widget numbers in prose.

## Supported JSX syntax & hooks

Write a single component function (or bare JSX root) with `useState(initial)` hooks:

```jsx
function App() {
  const [rate, setRate] = useState(5);
  const [active, setActive] = useState(true);
  const total = Math.round(1000 * (1 + rate / 100));
  return (
    <Card title="Estimate" subtitle="Adjust rate">
      <Row gap={12}>
        <Metric label="Rate" value={rate} unit="%" tone="info" />
        <Metric label="Total" value={total} prefix="$" tone="success" />
        <Badge label={active ? "Active" : "Paused"} tone={active ? "success" : "warning"} />
      </Row>
      <Slider label="Rate" value={rate} min={1} max={20} step={1} unit="%" onChange={setRate} />
      <Toggle label="Enabled" checked={active} onChange={setActive} />
      <Chart
        kind="bar"
        title="Projection"
        labels={["Y1", "Y2", "Y3"]}
        series={[{ name: "Balance", values: [total, Math.round(total * 1.1), Math.round(total * 1.2)], tone: "info" }]}
        prefix="$"
      />
      <Button label="Reset" style="ghost" onClick={() => setRate(5)} />
    </Card>
  );
}
```

## Exact native primitives & props

- **Layout:** `<Stack gap={10}>` (`<Box>`/`<div>`), `<Row gap={10}>` (`<HStack>`), `<Grid columns={2} gap={10}>`, `<Card title subtitle tone>`, `<Divider />` (`<hr />`)
- **Display:** `<Heading level={1|2|3} text>` (`<h1>`/`<h2>`/`<h3>`), `<Text text muted mono tone="muted">` (`<p>`/`<span>`), `<Metric label value prefix unit delta tone>` (`<Kpi>`), `<Badge label tone>` (`<Tag>`), `<Progress label value max tone>`, `<Callout title text tone>`
- **Controls:** `<Button label style="primary|secondary|ghost" disabled onClick>`, `<Slider label value min max step prefix unit onChange>`, `<Toggle label description checked onChange>` (`<Switch>`), `<Segmented label options={[...]} value onChange>`, `<Tabs active onChange>` containing `<Tab label>`, `<Input label value placeholder onChange>`
- **Data:** `<Chart kind="bar|hbar|line|area|donut" title labels={[...]} series={[{ name, values, tone }]} prefix unit />`, `<Table columns={[...]} rows={[[...]]} />`

## Rules

- Keep expressions pure and concise (arithmetic, comparisons, ternaries, template literals, `.map`/`.filter`/`.length`, `Math.round`/`min`/`max`/`abs`/`floor`/`ceil`).
- Tones: `"neutral"`, `"info"`, `"success"`, `"warning"`, `"danger"`.
- Output one self-contained ```` ```ui ```` block per interactive view; avoid external imports or browser DOM APIs.
