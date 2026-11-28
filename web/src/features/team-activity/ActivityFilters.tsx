import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Toggle } from "@/components/ui/toggle";
import { messageStatus, timeRanges } from "./teamActivity";

const kindOptions = [
  { value: "", label: "All types" },
  { value: "request", label: "Requests" },
  { value: "handoff", label: "Handoffs" },
  { value: "deliverable", label: "Deliverables" },
  { value: "question", label: "Questions" },
  { value: "review_request", label: "Reviews" },
  { value: "blocker", label: "Blockers" },
];

function localDateIso(offsetDays = 0): string {
  const d = new Date();
  d.setDate(d.getDate() + offsetDays);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

export function ActivityFilters({
  agent,
  kind,
  date,
  range,
  state,
  agentOptions,
  onAgentChange,
  onKindChange,
  onDateChange,
  onRangeChange,
  onStateChange,
}: {
  agent: string;
  kind: string;
  date: string;
  range: string;
  state: string;
  agentOptions: { value: string; label: string }[];
  onAgentChange: (value: string) => void;
  onKindChange: (value: string) => void;
  onDateChange: (next: string | ((cur: string) => string)) => void;
  onRangeChange: (value: string) => void;
  onStateChange: (value: string) => void;
}) {
  const statusOptions = [
    { value: "", label: "All statuses" },
    ...Object.entries(messageStatus).map(([value, { label }]) => ({
      value,
      label,
    })),
  ];

  return (
    <>
      <Select
        items={agentOptions}
        value={agent}
        onValueChange={(value) => onAgentChange(value ?? "")}
      >
        <SelectTrigger
          size="sm"
          aria-label="Filter by agent"
          className="w-36"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent align="end" alignItemWithTrigger={false}>
          <SelectGroup>
            {agentOptions.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.label}
              </SelectItem>
            ))}
          </SelectGroup>
        </SelectContent>
      </Select>
      <Select
        items={kindOptions}
        value={kind}
        onValueChange={(value) => onKindChange(value ?? "")}
      >
        <SelectTrigger
          size="sm"
          aria-label="Filter by message type"
          className="w-32"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent align="end" alignItemWithTrigger={false}>
          <SelectGroup>
            {kindOptions.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.label}
              </SelectItem>
            ))}
          </SelectGroup>
        </SelectContent>
      </Select>
      <div className="team-day" role="group" aria-label="Day">
        <Toggle
          size="sm"
          variant="outline"
          pressed={date === localDateIso(0)}
          onPressedChange={() => {
            // A day replaces the time range, as typing a date does.
            onRangeChange("");
            onDateChange((cur) =>
              cur === localDateIso(0) ? "" : localDateIso(0),
            );
          }}
        >
          Today
        </Toggle>
        <Toggle
          size="sm"
          variant="outline"
          pressed={date === localDateIso(-1)}
          onPressedChange={() => {
            // A day replaces the time range, as typing a date does.
            onRangeChange("");
            onDateChange((cur) =>
              cur === localDateIso(-1) ? "" : localDateIso(-1),
            );
          }}
        >
          Yesterday
        </Toggle>
        <Input
          type="date"
          density="compact"
          aria-label="Filter by day"
          className="w-34"
          value={date}
          onChange={(event) => {
            onDateChange(event.target.value);
            if (event.target.value) onRangeChange("");
          }}
        />
        {date ? (
          <Button
            type="button"
            size="xs"
            variant="ghost"
            aria-label="Clear day filter"
            onClick={() => onDateChange("")}
          >
            Clear
          </Button>
        ) : null}
      </div>
      <Select
        items={timeRanges}
        value={range}
        onValueChange={(value) => {
          const next = value ?? "";
          onRangeChange(next);
          if (next) onDateChange("");
        }}
      >
        <SelectTrigger
          size="sm"
          aria-label="Filter by time"
          className="w-32"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent align="end" alignItemWithTrigger={false}>
          <SelectGroup>
            {timeRanges.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.label}
              </SelectItem>
            ))}
          </SelectGroup>
        </SelectContent>
      </Select>
      <Select
        items={statusOptions}
        value={state}
        onValueChange={(value) => onStateChange(value ?? "")}
      >
        <SelectTrigger
          size="sm"
          aria-label="Filter by message status"
          className="w-32"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent align="end" alignItemWithTrigger={false}>
          <SelectGroup>
            {statusOptions.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.label}
              </SelectItem>
            ))}
          </SelectGroup>
        </SelectContent>
      </Select>
    </>
  );
}
