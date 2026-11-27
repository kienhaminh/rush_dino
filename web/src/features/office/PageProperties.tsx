import { useState, type ReactNode } from "react";
import {
  CalendarDays,
  CircleDot,
  Tag,
  UserRound,
  UserRoundCheck,
} from "lucide-react";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { PageProperties as Props, PageStatus } from "./api";
import { STATUS_LABELS } from "./officeModel";

const NONE = "__none";

/** A bot that can own or review a page. */
export interface TeamMember {
  id: string;
  name: string;
}

const STATUS_TONE: Record<PageStatus, string> = {
  not_started: "bg-muted text-muted-foreground",
  in_progress: "bg-accent text-accent-foreground",
  in_review: "bg-attention-surface text-attention",
  done: "bg-success-surface text-success",
};

function Row({
  icon,
  label,
  children,
}: {
  icon: ReactNode;
  label: string;
  children: ReactNode;
}) {
  return (
    <>
      <span className="flex h-7 items-center gap-2 px-1.5 whitespace-nowrap text-subtle-foreground [&_svg]:size-[15px] [&_svg]:text-icon">
        {icon}
        {label}
      </span>
      <div className="flex min-h-7 min-w-0 items-center">{children}</div>
    </>
  );
}

function Chip({
  className,
  children,
}: {
  className?: string;
  children: ReactNode;
}) {
  return (
    <span
      className={`inline-flex h-[22px] items-center rounded-sm px-2 text-xs ${className ?? "bg-muted text-foreground"}`}
    >
      {children}
    </span>
  );
}

const ghostTrigger = "h-7 min-w-0 justify-start [&>svg:last-child]:hidden";

function BotSelect({
  label,
  value,
  agents,
  onChange,
}: {
  label: string;
  value?: string;
  agents: TeamMember[];
  onChange: (id: string | undefined) => void;
}) {
  const items = [
    { value: NONE, label: "Empty" },
    ...agents.map((agent) => ({ value: agent.id, label: agent.name })),
  ];
  if (value && !agents.some((agent) => agent.id === value)) {
    items.push({ value, label: value });
  }
  return (
    <Select
      items={items}
      value={value ?? NONE}
      onValueChange={(next) => {
        if (typeof next !== "string") return;
        onChange(next === NONE ? undefined : next);
      }}
    >
      <SelectTrigger
        variant="ghost"
        aria-label={label}
        className={ghostTrigger}
      >
        {value ? (
          <span
            aria-hidden="true"
            className="grid size-5 place-items-center rounded-full bg-accent text-xs font-medium text-accent-foreground"
          >
            {(items.find((item) => item.value === value)?.label ?? value)
              .charAt(0)
              .toUpperCase()}
          </span>
        ) : null}
        <span className={value ? "" : "text-subtle-foreground"}>
          <SelectValue />
        </span>
      </SelectTrigger>
      <SelectContent align="start" alignItemWithTrigger={false}>
        <SelectGroup>
          {items.map((item) => (
            <SelectItem key={item.value} value={item.value}>
              {item.label}
            </SelectItem>
          ))}
        </SelectGroup>
      </SelectContent>
    </Select>
  );
}

function TagsField({
  tags,
  onChange,
}: {
  tags: string[];
  onChange: (tags: string[]) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [text, setText] = useState("");
  const commit = () => {
    setEditing(false);
    onChange(
      text
        .split(",")
        .map((tag) => tag.trim().slice(0, 40))
        .filter(Boolean)
        .slice(0, 10),
    );
  };
  if (editing) {
    return (
      <input
        autoFocus
        aria-label="Tags, separated by commas"
        value={text}
        onChange={(event) => setText(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter") commit();
          if (event.key === "Escape") setEditing(false);
        }}
        className="h-7 w-full rounded-sm bg-muted px-1.5 outline-none"
      />
    );
  }
  return (
    <button
      type="button"
      aria-label="Edit tags"
      onClick={() => {
        setText(tags.join(", "));
        setEditing(true);
      }}
      className="flex min-h-7 w-full flex-wrap items-center gap-1.5 rounded-sm px-1.5 text-left hover:bg-muted"
    >
      {tags.length ? (
        tags.map((tag, index) => (
          <Chip
            key={tag}
            className={
              index === 0 ? "bg-accent text-accent-foreground" : undefined
            }
          >
            {tag}
          </Chip>
        ))
      ) : (
        <span className="text-subtle-foreground">Empty</span>
      )}
    </button>
  );
}

export function PageProperties({
  properties,
  agents,
  onChange,
}: {
  properties: Props;
  agents: TeamMember[];
  onChange: (next: Props) => void;
}) {
  const statusItems = [
    { value: NONE, label: "Empty" },
    ...Object.entries(STATUS_LABELS).map(([value, label]) => ({
      value,
      label,
    })),
  ];
  const set = (patch: Partial<Props>) => onChange({ ...properties, ...patch });
  return (
    <div className="mb-3.5 grid grid-cols-[140px_minmax(0,1fr)] gap-y-0.5 text-sm">
      <Row icon={<CircleDot />} label="Status">
        <Select
          items={statusItems}
          value={properties.status ?? NONE}
          onValueChange={(next) => {
            if (typeof next !== "string") return;
            set({ status: next === NONE ? undefined : (next as PageStatus) });
          }}
        >
          <SelectTrigger
            variant="ghost"
            aria-label="Status"
            className={ghostTrigger}
          >
            {properties.status ? (
              <Chip className={STATUS_TONE[properties.status]}>
                {STATUS_LABELS[properties.status]}
              </Chip>
            ) : (
              <span className="text-subtle-foreground">Empty</span>
            )}
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {statusItems.map((item) => (
                <SelectItem key={item.value} value={item.value}>
                  {item.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
      </Row>
      <Row icon={<UserRound />} label="Owner">
        <BotSelect
          label="Owner"
          value={properties.owner}
          agents={agents}
          onChange={(owner) => set({ owner })}
        />
      </Row>
      <Row icon={<UserRoundCheck />} label="Reviewer">
        <BotSelect
          label="Reviewer"
          value={properties.reviewer}
          agents={agents}
          onChange={(reviewer) => set({ reviewer })}
        />
      </Row>
      <Row icon={<Tag />} label="Tags">
        <TagsField
          tags={properties.tags ?? []}
          onChange={(tags) => set({ tags })}
        />
      </Row>
      <Row icon={<CalendarDays />} label="Ship date">
        <input
          type="date"
          aria-label="Ship date"
          value={properties.shipDate ?? ""}
          onChange={(event) =>
            set({ shipDate: event.target.value || undefined })
          }
          className="h-7 max-w-full min-w-0 rounded-sm bg-transparent px-1.5 text-foreground outline-none hover:bg-muted focus-visible:bg-muted"
        />
      </Row>
    </div>
  );
}
