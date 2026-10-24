import {
  createContext,
  useContext,
  useId,
  useMemo,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import {
  Bar,
  BarChart,
  CartesianGrid,
  Cell,
  Line,
  LineChart,
  Area,
  AreaChart,
  Pie,
  PieChart,
  XAxis,
  YAxis,
} from "recharts";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
  type ChartConfig,
} from "@/components/ui/chart";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Progress } from "@/components/ui/progress";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Separator } from "@/components/ui/separator";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Textarea } from "@/components/ui/textarea";
import { cn } from "@/lib/utils";
import {
  declare,
  displayString,
  evaluate,
  literalName,
  truthy,
} from "./evaluate";
import type { Scope, UiBlock, UiNode, UiValue } from "./types";
import { InlineUiSend } from "./send";
import "./inline-ui.css";

type MessageScope = {
  scope: Scope;
  set: (name: string, value: UiValue) => void;
};
const MessageUi = createContext<MessageScope>({ scope: {}, set: () => {} });

/** One scope for every `ui` block of a message, so a later block reads an earlier `State`. */
export function InlineUiMessage({
  blocks,
  children,
}: {
  blocks: UiBlock[];
  children: ReactNode;
}) {
  const [edited, setEdited] = useState<Scope>({});
  const scope = useMemo(
    () =>
      declare(
        blocks.map((block) => block.nodes),
        edited,
      ),
    [blocks, edited],
  );
  const value = useMemo(
    () => ({
      scope,
      set: (name: string, next: UiValue) =>
        setEdited((current) => ({ ...current, [name]: next })),
    }),
    [scope],
  );
  return <MessageUi.Provider value={value}>{children}</MessageUi.Provider>;
}

export function InlineUi({ block }: { block: UiBlock }) {
  return (
    <div className="inline-ui" data-slot="inline-ui">
      <Nodes nodes={block.nodes} />
    </div>
  );
}

function Nodes({ nodes }: { nodes: UiNode[] }) {
  return nodes.map((node, index) => <Node key={index} node={node} />);
}

function Node({ node }: { node: UiNode }) {
  const { scope } = useContext(MessageUi);
  if (node.kind === "text")
    return node.parts
      .map((part) => displayString(evaluate(part, scope)))
      .join("");
  const Component = COMPONENTS[node.component];
  return Component ? <Component node={node} /> : null;
}

type ElementNode = Extract<UiNode, { kind: "element" }>;

function useProps(node: ElementNode) {
  const { scope, set } = useContext(MessageUi);
  const prop = (name: string): UiValue => {
    const expr = node.props?.[name];
    return expr ? evaluate(expr, scope) : null;
  };
  const text = (name: string) => displayString(prop(name));
  const bind = literalName(node.props?.bind);
  return {
    prop,
    text,
    bound: bind ? (scope[bind] ?? null) : null,
    setBound: (value: UiValue) => bind && set(bind, value),
    children: <Nodes nodes={node.children ?? []} />,
  };
}

const gap = (value: UiValue, fallback: number): CSSProperties["gap"] =>
  `calc(var(--spacing) * ${2 * (typeof value === "number" ? value : fallback)})`;

const toneClass: Record<string, string> = {
  muted: "text-muted-foreground",
  success: "text-[var(--success)]",
  warning: "text-[var(--attention)]",
  danger: "text-destructive",
};

const badgeVariant = {
  default: "default",
  secondary: "secondary",
  outline: "outline",
  success: "positive",
  warning: "attention",
  danger: "destructive",
} as const;

type Option = { key: string; label: string; value: UiValue };

function options(value: UiValue): Option[] {
  if (!Array.isArray(value)) return [];
  return value.map((option, index) => {
    if (option && typeof option === "object" && !Array.isArray(option)) {
      const raw = "value" in option ? option.value : (option.label ?? null);
      return {
        key: String(index),
        label: displayString(option.label ?? raw),
        value: raw,
      };
    }
    return { key: String(index), label: displayString(option), value: option };
  });
}

const keyOf = (list: Option[], value: UiValue) =>
  list.find((option) => JSON.stringify(option.value) === JSON.stringify(value))
    ?.key ?? null;

const rows = (value: UiValue) =>
  Array.isArray(value)
    ? value.filter(
        (row): row is Record<string, UiValue> =>
          !!row && typeof row === "object" && !Array.isArray(row),
      )
    : [];

const seriesKeys = (value: UiValue, fallback: string) =>
  typeof value === "string"
    ? [value]
    : Array.isArray(value) && value.length
      ? value.map(displayString)
      : [fallback];

const series = (n: number) => `var(--inline-ui-series-${(n % 8) + 1})`;

function chartConfig(keys: string[]): ChartConfig {
  return Object.fromEntries(
    keys.map((key, index) => [key, { label: key, color: series(index) }]),
  );
}

function ChartFrame({
  title,
  height,
  config,
  children,
}: {
  title: string;
  height: UiValue;
  config: ChartConfig;
  children: React.ComponentProps<typeof ChartContainer>["children"];
}) {
  return (
    <figure className="inline-ui-chart">
      {title && <figcaption>{title}</figcaption>}
      <ChartContainer
        config={config}
        className="aspect-auto w-full"
        style={{ height: typeof height === "number" ? height : 220 }}
      >
        {children}
      </ChartContainer>
    </figure>
  );
}

type Renderer = (props: { node: ElementNode }) => ReactNode;

const COMPONENTS: Record<string, Renderer> = {
  Stack: ({ node }) => {
    const { prop, children } = useProps(node);
    const row = prop("direction") === "row";
    return (
      <div
        className="inline-ui-stack"
        data-direction={row ? "row" : "column"}
        data-align={displayString(prop("align")) || undefined}
        data-justify={displayString(prop("justify")) || undefined}
        data-wrap={truthy(prop("wrap")) || undefined}
        style={{ gap: gap(prop("gap"), row ? 2 : 3) }}
      >
        {children}
      </div>
    );
  },
  Grid: ({ node }) => {
    const { prop, children } = useProps(node);
    const columns = prop("columns");
    return (
      <div
        className="inline-ui-grid"
        style={{
          gap: gap(prop("gap"), 3),
          gridTemplateColumns:
            typeof columns === "number"
              ? `repeat(${Math.max(1, Math.min(6, columns))}, minmax(0, 1fr))`
              : undefined,
        }}
      >
        {children}
      </div>
    );
  },
  Section: ({ node }) => {
    const { text, children } = useProps(node);
    return (
      <section className="inline-ui-section">
        {(text("title") || text("description")) && (
          <header>
            {text("title") && <h3>{text("title")}</h3>}
            {text("description") && <p>{text("description")}</p>}
          </header>
        )}
        {children}
      </section>
    );
  },
  Divider: () => <Separator className="my-1" />,
  Heading: ({ node }) => {
    const { text, children } = useProps(node);
    return (
      <p
        className="inline-ui-heading"
        data-size={text("size") || "md"}
        role="heading"
      >
        {children}
      </p>
    );
  },
  Text: ({ node }) => {
    const { text, children } = useProps(node);
    return (
      <p
        className={cn("inline-ui-text", toneClass[text("tone")])}
        data-size={text("size") || "md"}
        data-weight={text("weight") || undefined}
      >
        {children}
      </p>
    );
  },
  Badge: ({ node }) => {
    const { text, children } = useProps(node);
    const tone = text("tone") as keyof typeof badgeVariant;
    return <Badge variant={badgeVariant[tone] ?? "default"}>{children}</Badge>;
  },
  Metric: ({ node }) => {
    const { text } = useProps(node);
    return (
      <div className="inline-ui-metric">
        <span>{text("label")}</span>
        <strong className={toneClass[text("tone")]}>{text("value")}</strong>
        {text("hint") && <small>{text("hint")}</small>}
      </div>
    );
  },
  Progress: ({ node }) => {
    const { prop, text } = useProps(node);
    const value =
      typeof prop("value") === "number" ? (prop("value") as number) : 0;
    const max = typeof prop("max") === "number" ? (prop("max") as number) : 100;
    return (
      <div className="inline-ui-progress">
        <div>
          <span>{text("label")}</span>
          <span className="tabular-nums">
            {displayString(value)} / {displayString(max)}
          </span>
        </div>
        <Progress
          value={max > 0 ? Math.min(100, Math.max(0, (value / max) * 100)) : 0}
          aria-label={text("label") || "Progress"}
        />
      </div>
    );
  },
  Callout: ({ node }) => {
    const { text, children } = useProps(node);
    return (
      <aside className="inline-ui-callout" data-tone={text("tone") || "info"}>
        {text("title") && <strong>{text("title")}</strong>}
        <div>{children}</div>
      </aside>
    );
  },
  List: ({ node }) => {
    const { prop } = useProps(node);
    const items = prop("items");
    const List = truthy(prop("ordered")) ? "ol" : "ul";
    return (
      <List className="inline-ui-list">
        {Array.isArray(items) &&
          items.map((item, index) => (
            <li key={index}>{displayString(item)}</li>
          ))}
      </List>
    );
  },
  Table: ({ node }) => {
    const { prop } = useProps(node);
    const data = prop("rows");
    const list = Array.isArray(data) ? data : [];
    const columns = prop("columns");
    const first = rows(list)[0];
    const keys = Array.isArray(columns)
      ? columns.map((column) =>
          column && typeof column === "object" && !Array.isArray(column)
            ? {
                key: displayString(column.key),
                label: displayString(column.label ?? column.key),
              }
            : { key: displayString(column), label: displayString(column) },
        )
      : first
        ? Object.keys(first).map((key) => ({ key, label: key }))
        : [];
    return (
      <Table className="inline-ui-table">
        {keys.length > 0 && (
          <TableHeader>
            <TableRow>
              {keys.map((column) => (
                <TableHead key={column.key}>{column.label}</TableHead>
              ))}
            </TableRow>
          </TableHeader>
        )}
        <TableBody>
          {list.map((row, index) => (
            <TableRow key={index}>
              {Array.isArray(row)
                ? row.map((cell, i) => (
                    <TableCell key={i}>{displayString(cell)}</TableCell>
                  ))
                : row && typeof row === "object"
                  ? keys.map((column) => (
                      <TableCell key={column.key}>
                        {displayString(row[column.key])}
                      </TableCell>
                    ))
                  : [<TableCell key="value">{displayString(row)}</TableCell>]}
            </TableRow>
          ))}
        </TableBody>
      </Table>
    );
  },
  BarChart: ({ node }) => {
    const { prop, text } = useProps(node);
    const x = text("x") || "label";
    const ys = seriesKeys(prop("y"), "value");
    const horizontal = truthy(prop("horizontal"));
    const stacked = truthy(prop("stacked"));
    return (
      <ChartFrame
        title={text("title")}
        height={prop("height")}
        config={chartConfig(ys)}
      >
        <BarChart
          data={rows(prop("data"))}
          layout={horizontal ? "vertical" : "horizontal"}
        >
          <CartesianGrid vertical={horizontal} horizontal={!horizontal} />
          {horizontal ? (
            <>
              <XAxis type="number" tickLine={false} axisLine={false} />
              <YAxis
                type="category"
                dataKey={x}
                tickLine={false}
                axisLine={false}
                width={96}
              />
            </>
          ) : (
            <>
              <XAxis dataKey={x} tickLine={false} axisLine={false} />
              <YAxis tickLine={false} axisLine={false} width={40} />
            </>
          )}
          <ChartTooltip content={<ChartTooltipContent />} />
          {ys.map((key) => (
            <Bar
              key={key}
              dataKey={key}
              fill={`var(--color-${key})`}
              radius={4}
              stackId={stacked ? "stack" : undefined}
            />
          ))}
        </BarChart>
      </ChartFrame>
    );
  },
  LineChart: ({ node }) => {
    const { prop, text } = useProps(node);
    const x = text("x") || "label";
    const ys = seriesKeys(prop("y"), "value");
    const data = rows(prop("data"));
    const axes = (
      <>
        <CartesianGrid vertical={false} />
        <XAxis dataKey={x} tickLine={false} axisLine={false} />
        <YAxis tickLine={false} axisLine={false} width={40} />
        <ChartTooltip content={<ChartTooltipContent />} />
      </>
    );
    return (
      <ChartFrame
        title={text("title")}
        height={prop("height")}
        config={chartConfig(ys)}
      >
        {truthy(prop("area")) ? (
          <AreaChart data={data}>
            {axes}
            {ys.map((key) => (
              <Area
                key={key}
                dataKey={key}
                type="monotone"
                stroke={`var(--color-${key})`}
                fill={`var(--color-${key})`}
                fillOpacity={0.15}
              />
            ))}
          </AreaChart>
        ) : (
          <LineChart data={data}>
            {axes}
            {ys.map((key) => (
              <Line
                key={key}
                dataKey={key}
                type="monotone"
                stroke={`var(--color-${key})`}
                strokeWidth={2}
                dot={false}
              />
            ))}
          </LineChart>
        )}
      </ChartFrame>
    );
  },
  PieChart: ({ node }) => {
    const { prop, text } = useProps(node);
    const label = text("label") || "label";
    const value = text("value") || "value";
    const data = rows(prop("data"));
    const config: ChartConfig = Object.fromEntries(
      data.map((row, index) => [
        displayString(row[label]),
        { label: displayString(row[label]), color: series(index) },
      ]),
    );
    return (
      <ChartFrame title={text("title")} height={prop("height")} config={config}>
        <PieChart>
          <ChartTooltip
            content={<ChartTooltipContent nameKey={label} hideLabel />}
          />
          <Pie
            data={data}
            dataKey={value}
            nameKey={label}
            innerRadius={truthy(prop("donut")) ? "55%" : 0}
            strokeWidth={2}
          >
            {data.map((_, index) => (
              <Cell key={index} fill={series(index)} />
            ))}
          </Pie>
        </PieChart>
      </ChartFrame>
    );
  },
  Slider: ({ node }) => {
    const { prop, text, bound, setBound } = useProps(node);
    const id = useId();
    const min = typeof prop("min") === "number" ? (prop("min") as number) : 0;
    const max = typeof prop("max") === "number" ? (prop("max") as number) : 100;
    const step =
      typeof prop("step") === "number" ? (prop("step") as number) : 1;
    return (
      <Field className="inline-ui-slider">
        <div>
          <FieldLabel htmlFor={id}>{text("label")}</FieldLabel>
          <output htmlFor={id} className="tabular-nums">
            {displayString(bound)}
            {text("suffix")}
          </output>
        </div>
        <input
          id={id}
          type="range"
          min={min}
          max={max}
          step={step}
          value={typeof bound === "number" ? bound : min}
          onChange={(event) => setBound(Number(event.target.value))}
        />
      </Field>
    );
  },
  Select: ({ node }) => {
    const { prop, text, bound, setBound } = useProps(node);
    const id = useId();
    const list = options(prop("options"));
    return (
      <Field className="inline-ui-field">
        {text("label") && <FieldLabel htmlFor={id}>{text("label")}</FieldLabel>}
        <Select
          items={list.map(({ key, label }) => ({ value: key, label }))}
          value={keyOf(list, bound)}
          onValueChange={(key) => {
            const option = list.find((candidate) => candidate.key === key);
            if (option) setBound(option.value);
          }}
        >
          <SelectTrigger id={id} className="w-full min-w-0 sm:w-64">
            <SelectValue placeholder={text("placeholder") || "Choose…"} />
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {list.map(({ key, label }) => (
                <SelectItem key={key} value={key}>
                  {label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
      </Field>
    );
  },
  Toggle: ({ node }) => {
    const { text, bound, setBound } = useProps(node);
    const id = useId();
    return (
      <Field orientation="horizontal" className="inline-ui-field">
        <Checkbox
          id={id}
          checked={truthy(bound)}
          onCheckedChange={(checked) => setBound(checked === true)}
        />
        <FieldContent>
          <FieldLabel htmlFor={id}>{text("label")}</FieldLabel>
          {text("description") && (
            <FieldDescription>{text("description")}</FieldDescription>
          )}
        </FieldContent>
      </Field>
    );
  },
  Choice: ({ node }) => {
    const { prop, text, bound, setBound } = useProps(node);
    const id = useId();
    const list = options(prop("options"));
    const label = text("label");
    if (truthy(prop("multiple"))) {
      const chosen = Array.isArray(bound) ? bound : [];
      const picked = (option: Option) =>
        chosen.some(
          (value) => JSON.stringify(value) === JSON.stringify(option.value),
        );
      return (
        <fieldset className="inline-ui-choice">
          {label && <legend>{label}</legend>}
          {list.map((option) => (
            <Field key={option.key} orientation="horizontal">
              <Checkbox
                id={`${id}-${option.key}`}
                checked={picked(option)}
                onCheckedChange={(checked) =>
                  setBound(
                    checked
                      ? [...chosen, option.value]
                      : chosen.filter(
                          (value) =>
                            JSON.stringify(value) !==
                            JSON.stringify(option.value),
                        ),
                  )
                }
              />
              <FieldLabel htmlFor={`${id}-${option.key}`}>
                {option.label}
              </FieldLabel>
            </Field>
          ))}
        </fieldset>
      );
    }
    return (
      <fieldset className="inline-ui-choice">
        {label && <legend>{label}</legend>}
        <RadioGroup
          value={keyOf(list, bound)}
          onValueChange={(key) => {
            const option = list.find((candidate) => candidate.key === key);
            if (option) setBound(option.value);
          }}
        >
          {list.map((option) => (
            <Field key={option.key} orientation="horizontal">
              <RadioGroupItem id={`${id}-${option.key}`} value={option.key} />
              <FieldLabel htmlFor={`${id}-${option.key}`}>
                {option.label}
              </FieldLabel>
            </Field>
          ))}
        </RadioGroup>
      </fieldset>
    );
  },
  TextInput: ({ node }) => {
    const { prop, text, bound, setBound } = useProps(node);
    const id = useId();
    const common = {
      id,
      value: displayString(bound),
      placeholder: text("placeholder") || undefined,
      onChange: (event: { target: { value: string } }) =>
        setBound(event.target.value),
    };
    return (
      <Field className="inline-ui-field">
        {text("label") && <FieldLabel htmlFor={id}>{text("label")}</FieldLabel>}
        {truthy(prop("multiline")) ? (
          <Textarea {...common} />
        ) : (
          <Input {...common} />
        )}
      </Field>
    );
  },
  SendButton: ({ node }) => {
    const { prop, text } = useProps(node);
    const send = useContext(InlineUiSend);
    const message = text("message").trim();
    const variant = text("variant");
    return (
      <Button
        className="inline-ui-send"
        variant={
          variant === "outline" || variant === "secondary" ? variant : "default"
        }
        disabled={!send || !message || truthy(prop("disabled"))}
        onClick={() => send?.(message)}
      >
        {text("label")}
      </Button>
    );
  },
  State: () => null,
  Let: () => null,
};
