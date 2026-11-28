import {
  ArrowDownUp,
  CalendarDays,
  FileText,
  MessageSquareQuote,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Toggle } from "@/components/ui/toggle";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { DerivedRecord, MemoryFile } from "./api";
import {
  actorLabel,
  formatDay,
  shortName,
  type ActorFilter,
  type KindFilter,
  type RecordOrder,
  type StatusFilter,
} from "./brain-model";
import { BrainAvatar, UsageMeter } from "./BrainLayout";

export function MemoryFilters({
  kind,
  counts,
  notesCount,
  actors,
  actor,
  order,
  status,
  onKindChange,
  onActorChange,
  onOrderChange,
  onStatusToggle,
}: {
  kind: KindFilter;
  counts: { all: number; memory: number; guidance: number };
  notesCount: number;
  actors: ActorFilter[];
  actor: ActorFilter;
  order: RecordOrder;
  status: StatusFilter;
  onKindChange: (kind: KindFilter) => void;
  onActorChange: (actor: ActorFilter) => void;
  onOrderChange: (order: RecordOrder) => void;
  onStatusToggle: () => void;
}) {
  return (
    <div className="brain-filters">
      <ToggleGroup
        className="flex-wrap"
        size="sm"
        value={[kind]}
        aria-label="Kind"
        onValueChange={(values) => {
          const next = values[0] as KindFilter | undefined;
          if (next) onKindChange(next);
        }}
      >
        <ToggleGroupItem value="all">
          All{" "}
          <span className="font-normal text-subtle-foreground tabular-nums">
            {counts.all}
          </span>
        </ToggleGroupItem>
        <ToggleGroupItem value="memory">
          <i className="brain-key" data-kind="memory" aria-hidden="true" />
          Memory{" "}
          <span className="font-normal text-subtle-foreground tabular-nums">
            {counts.memory}
          </span>
        </ToggleGroupItem>
        <ToggleGroupItem value="guidance">
          <i className="brain-key" data-kind="guidance" aria-hidden="true" />
          Guidance{" "}
          <span className="font-normal text-subtle-foreground tabular-nums">
            {counts.guidance}
          </span>
        </ToggleGroupItem>
        <ToggleGroupItem value="notes">
          <i className="brain-key" data-kind="notes" aria-hidden="true" />
          Notes{" "}
          <span className="font-normal text-subtle-foreground tabular-nums">
            {notesCount}
          </span>
        </ToggleGroupItem>
      </ToggleGroup>
      {actors.length > 0 ? (
        <div className="brain-by" role="group" aria-label="Learned by">
          <span className="text-subtle-foreground">Learned by</span>
          {actors.map((value) => {
            const name = actorLabel(value);
            return (
              <button
                key={value}
                type="button"
                className="brain-actor"
                aria-pressed={actor === value}
                aria-label={name}
                title={name}
                onClick={() => onActorChange(actor === value ? "all" : value)}
              >
                <BrainAvatar name={name} />
              </button>
            );
          })}
        </div>
      ) : null}
      <div className="ml-auto flex items-center gap-1">
        <Toggle
          type="button"
          size="sm"
          pressed={order === "used"}
          onPressedChange={(pressed) =>
            onOrderChange(pressed ? "used" : "recent")
          }
        >
          <ArrowDownUp aria-hidden="true" data-icon="inline-start" />
          Most used
        </Toggle>
        <button
          type="button"
          className="brain-retired"
          aria-pressed={status === "retired"}
          onClick={onStatusToggle}
        >
          Retired
        </button>
      </div>
    </div>
  );
}

export function RecordRow({
  record,
  learner,
  selected,
  onSelect,
}: {
  record: DerivedRecord;
  learner: string;
  selected: boolean;
  onSelect: () => void;
}) {
  const uses = record.effect?.opportunities;
  const count = record.evidence.length;
  return (
    <button
      type="button"
      className="brain-row"
      data-kind={record.kind}
      aria-current={selected ? "true" : undefined}
      onClick={onSelect}
    >
      <i className="brain-row-bar" aria-hidden="true" />
      <span className="brain-row-text">
        {record.text}
        {record.status === "waiting" ? (
          <Badge variant="secondary">Waiting</Badge>
        ) : null}
      </span>
      <span className="brain-row-meta">
        <MessageSquareQuote aria-hidden="true" />
        <span>
          {count} {count === 1 ? "observation" : "observations"}
        </span>
      </span>
      <span className="brain-row-meta brain-row-learner">
        <BrainAvatar name={learner} />
        <span>{learner}</span>
      </span>
      <span className="brain-row-use">
        {uses === undefined ? (
          <span className="text-subtle-foreground">—</span>
        ) : (
          <>
            <UsageMeter uses={uses} />
            {uses}×
          </>
        )}
      </span>
    </button>
  );
}

export function NoteRow({
  file,
  selected,
  onSelect,
}: {
  file: MemoryFile;
  selected: boolean;
  onSelect: () => void;
}) {
  const core = file.name === "MEMORY.md";
  return (
    <button
      type="button"
      className="brain-row"
      data-kind="notes"
      aria-current={selected ? "true" : undefined}
      onClick={onSelect}
    >
      <i className="brain-row-bar" aria-hidden="true" />
      <span className="brain-row-text font-mono text-xs">
        {shortName(file)}
      </span>
      <span className="brain-row-meta">
        {core ? (
          <FileText aria-hidden="true" />
        ) : (
          <CalendarDays aria-hidden="true" />
        )}
        <span>{core ? "Core memory" : "Daily note"}</span>
      </span>
      <span className="brain-row-meta brain-row-learner" />
      <span className="brain-row-use">
        {file.updatedAt ? formatDay(file.updatedAt) : ""}
      </span>
    </button>
  );
}
