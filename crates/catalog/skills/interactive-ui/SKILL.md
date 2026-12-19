---
name: interactive-ui
description: Design and emit native interactive UI cards, dashboards, calculators, charts, tables, and diagrams in RushDino chat using compact YAML specs and bespoke content blocks.
metadata:
  category: ui
  tags: interactive ui, yaml ui, dashboard, chart, diagram, mermaid, kpi, table, calculator, card, bubble
---

# Interactive UI

Build native Rust/GPUI cards, calculators, dashboards, charts, tables, and diagrams directly inside chat replies using compact YAML specs or bespoke Markdown blocks.

## Choose the right bubble

- **Plain prose**: short conversational answers and status updates.
- **Markdown tables, checklists, and callouts**: simple 2–4 column reference tables, `- [ ]` task lists, and GitHub callouts (`> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, `[!CAUTION]`). Separate blocks with blank lines.
- **Data blocks (`csv`, `json`, `yaml`, `toml`)**: raw structured payloads or tabular datasets the operator may want to inspect or copy raw.
- **Standalone Mermaid (` ```mermaid `)**: pure architecture, sequence, state, ER, or timeline diagrams without surrounding controls.
- **Interactive UI (`send_user(ui: ...)` or ` ```ui `)**: KPI overviews, live calculators, tabbed comparisons, searchable/sortable tables, charts, clickable diagrams, or multi-part views.
- **Blocking decisions**: use `request_user_input` when you need the user to pick an option or fill a form before you can continue.

## Delivery channels

- **Direct chat (`send_user`)**: pass `ui` as a compact YAML string alongside 1–2 short conversational sentences in `text`. Never repeat widget numbers, rows, or labels in prose.
- **Inline fence (` ```ui ` or ` ```rushui `)**: also renders natively inside direct chat or `group_chat` messages and replies.
- **Standalone tool (`render_ui`)**: accepts an equivalent object `spec` with `title` and a plain-text `summary` for previews.
- **Telegram**: shows plain text only, so widgets are not available there: no `render_ui`, `ui` or ` ```ui ` fence. Reply with prose, a short list, or a Markdown table instead.

## Root YAML schema

- `title` (optional, max 160 chars): short header shown above the interactive canvas.
- `summary` (optional, max 2000 chars): concise plain-text fallback for previews and search history.
- `state` (optional): `{ key: number | boolean | string }` initial values for reactive controls and expressions.
- `blocks` (preferred; `children` or `body` also accepted): list of up to 150 UI nodes, max nesting depth 12.

## Native node reference

### Layout
- `stack`: `gap?`, `children` (vertical column)
- `row`: `gap?`, `children` (horizontal group)
- `grid`: `columns?` (`1..=4`), `gap?`, `children`
- `card`: `title?`, `subtitle?`, `tone?`, `children`
- `callout`: `title?`, `text`, `tone?`
- `divider`: thin horizontal separator

### Display
- `text`: `text` (supports `{{expr}}`), `style?` (`kicker | title | body | muted | mono`)
- `kpi`: `label`, `value?` or `expr?`, `format?` (`number | compact | percent | currency`), `prefix?`, `unit?`, `delta?`, `delta_tone?` (`up | down | flat`)
- `badge`: `label`, `tone?`
- `progress`: `label?`, `value?` or `expr?`, `max?`, `tone?`

### Interactive controls
- `tabs`: `active?` (0-based index), `tabs: [{ label, children }]`
- `segmented`: `state_key`, `label?`, `options` (array of non-empty strings)
- `slider`: `state_key`, `label?`, `min`, `max` (`min < max`), `step?`, `prefix?`, `unit?`
- `toggle`: `state_key`, `label`, `description?`
- `accordion`: `items: [{ title, open?, children }]`
- `table`: `columns` (strings), `rows` (2D array), `searchable?`, `sortable?`; or `file` (see Data from files) in place of `rows`, where `columns` picks and orders the file's columns
- `button`: `label`, `action`, `style?` (`primary | secondary | ghost`). `action` is text sent as the user's message when clicked, or `{ copy: text }`, or `{ open: link }` for an `https://` page or a `rushdino://space/…` file; supports `{{expr}}`

### Charts and diagrams
- `chart`: `kind` (`bar | hbar | line | area | donut`), `title?`, `labels`, `series: [{ name, values? | exprs?, tone? }]`, `prefix?`, `unit?`, `height?`; or `file` with `x?` (the label column, first by default) and `series?: [{ column, name?, tone? }]` (every number column by default)
- `diagram`: `title?`, and either Mermaid `source` (`flowchart`, `sequenceDiagram`, `stateDiagram-v2`, `erDiagram`, `timeline`) or structured `graph: { type: flowchart | sequence | timeline, direction?: LR | TD, groups?, nodes: [{ id, label, subtitle?, detail?, tone?, action? }], edges: [{ from, to, label?, style?: solid | dashed }] }`

### Tones and expressions
- **Tones**: `neutral`, `accent`, `success`, `attention`, `danger`, `muted`.
- **Expressions (`expr` or `{{expr}}`)**: `+`, `-`, `*`, `/`, `%`, `==`, `!=`, `<`, `<=`, `>`, `>=`, `min`, `max`, `round`, `floor`, `ceil`, `abs`, `clamp`, `if(cond, a, b)`, `pow`, `currency(v)`, `compact(v)`, `percent(v)`, `number(v)`. An expression may name only keys from `state` or a control's `state_key`; one it cannot read shows `—`.

### Data from files
- A `table` or `chart` can show a Space file instead of retyping its data: `file: rushdino://space/<spaceId>/<url-encoded path>` naming a `.csv` with a header row or a `.json` list of records. The desktop reads the file when the widget opens, so it shows the file's current rows (up to 1,000).

## Compact YAML recipes

### 1. KPI overview grid (prefer over dot-separated metric strings)
```yaml
title: Sprint Status
summary: 18 completed, 4 in review, and 1 blocked this sprint.
blocks:
  - type: grid
    columns: 3
    children:
      - type: kpi
        label: Completed
        value: 18
        tone: success
      - type: kpi
        label: In Review
        value: 4
      - type: kpi
        label: Blocked
        value: 1
        tone: attention
```

### 2. Reactive calculator with sliders, toggle, and action button
```yaml
title: Monthly Plan Estimator
summary: Interactive seat and billing estimator.
state:
  seats: 12
  annual: true
blocks:
  - type: slider
    state_key: seats
    label: Seats
    min: 1
    max: 100
    step: 1
  - type: toggle
    state_key: annual
    label: Annual billing
    description: Save 20% with yearly billing
  - type: grid
    columns: 2
    children:
      - type: kpi
        label: Effective Rate
        expr: "if(annual, 16, 20)"
        format: currency
        prefix: "$"
        unit: /seat
      - type: kpi
        label: Monthly Total
        expr: "seats * if(annual, 16, 20)"
        format: currency
        prefix: "$"
  - type: button
    label: Apply {{seats}} Seats
    action: "Apply plan for {{seats}} seats (annual={{annual}})"
    style: primary
```

### 3. Tabbed comparison with searchable table and chart
```yaml
title: Runtime Comparison
summary: Latency and cost comparison across runtimes.
blocks:
  - type: tabs
    active: 0
    tabs:
      - label: Benchmarks
        children:
          - type: chart
            kind: bar
            title: P95 Latency (ms)
            labels: [Rust, Go, Node]
            series:
              - name: P95
                values: [14, 28, 72]
                tone: accent
            unit: ms
      - label: Breakdown
        children:
          - type: table
            columns: [Runtime, Memory, P95]
            rows:
              - [Rust, "18 MB", "14 ms"]
              - [Go, "42 MB", "28 ms"]
              - [Node, "115 MB", "72 ms"]
            searchable: true
            sortable: true
```

### 4. Interactive architecture diagram with clickable nodes
```yaml
title: Request Pipeline
summary: Client to Gateway to Worker execution flow.
blocks:
  - type: diagram
    graph:
      type: flowchart
      direction: LR
      nodes:
        - id: client
          label: Desktop UI
          subtitle: GPUI client
          tone: neutral
        - id: api
          label: Gateway API
          subtitle: Auth and routing
          tone: accent
          action: Inspect Gateway routing rules
        - id: worker
          label: Agent Worker
          subtitle: Tool execution
          tone: success
      edges:
        - from: client
          to: api
          label: HTTPS
        - from: api
          to: worker
          label: Queue
          style: dashed
```

### 5. Chart and table from a Space file, with copy and open buttons
```yaml
title: Q3 Sales
summary: Monthly revenue from reports/sales.csv.
blocks:
  - type: chart
    kind: line
    file: rushdino://space/<spaceId>/reports%2Fsales.csv
    x: month
    series:
      - column: revenue
        tone: accent
  - type: table
    file: rushdino://space/<spaceId>/reports%2Fsales.csv
    columns: [month, revenue]
    sortable: true
  - type: row
    children:
      - type: button
        label: Open sales.csv
        action:
          open: rushdino://space/<spaceId>/reports%2Fsales.csv
      - type: button
        label: Copy the query
        action:
          copy: SELECT month, revenue FROM sales
        style: ghost
```

## Design rules

- Prefer `grid` (`columns: 2..=4`) or `kpi` cards instead of packing metrics into one line separated by middle dots, pipes, or bullets.
- Keep labels concrete: button labels must name the exact action (for example `"Apply 12 Seats"` or `"Inspect Gateway"`), never generic `"OK"` or `"Submit"`.
- Include a concise `summary` whenever sending `ui` so previews and search history still carry useful context.
