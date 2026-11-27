import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { StatusDot } from "@/components/ui/status-dot";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import {
  brainKeys,
  dreamsApi,
  type DerivedRecord,
  type DreamChange,
  type DreamRun,
} from "./api";
import {
  formatUpdated,
  kindLabel,
  matchesQuery,
  runDot,
  runStatusLabel,
  statusLabel,
  tierLabel,
  triggerLabel,
} from "./brain-model";
import { BrainEmptyNote, BrainSplit } from "./BrainLayout";

type Section = "runs" | "journal" | "records";

/** What each dream read and did; view only. */
export function DreamsTab({ query }: { query: string }) {
  const [section, setSection] = useState<Section>("runs");
  const runs = useQuery({
    queryKey: brainKeys.dreamRuns,
    queryFn: ({ signal }) => dreamsApi.runs(signal),
  });
  const journal = useQuery({
    queryKey: brainKeys.dreamJournal,
    queryFn: ({ signal }) => dreamsApi.journal(signal),
  });
  const records = useQuery({
    queryKey: brainKeys.dreamRecords,
    queryFn: ({ signal }) => dreamsApi.records(signal),
  });

  const runItems = (runs.data?.runs ?? []).filter((run) =>
    matchesQuery(query, run.trigger, run.status, run.detail),
  );
  const changeItems = (journal.data?.changes ?? []).filter((change) =>
    matchesQuery(
      query,
      change.operation,
      change.status,
      change.text,
      change.reason,
    ),
  );
  const recordItems = (records.data?.records ?? []).filter((record) =>
    matchesQuery(
      query,
      record.text,
      record.subject,
      record.attribute,
      record.kind,
    ),
  );
  const active =
    section === "runs" ? runs : section === "journal" ? journal : records;

  return (
    <BrainSplit label="Dreams">
      <div className="brain-filters">
        <p className="brain-lede">
          Dreams run on a schedule, overnight or while idle. Each one reads new
          conversations and keeps Memory, Guidance and pins up to date.
        </p>
        <span className="brain-filters-end">
          <ToggleGroup
            variant="segmented"
            size="sm"
            value={[section]}
            aria-label="Dreams section"
            onValueChange={(values) => {
              const next = values[0] as Section | undefined;
              if (next) setSection(next);
            }}
          >
            <ToggleGroupItem value="runs">
              Runs <span className="brain-count">{runItems.length}</span>
            </ToggleGroupItem>
            <ToggleGroupItem value="journal">
              Journal <span className="brain-count">{changeItems.length}</span>
            </ToggleGroupItem>
            <ToggleGroupItem value="records">
              Records <span className="brain-count">{recordItems.length}</span>
            </ToggleGroupItem>
          </ToggleGroup>
        </span>
      </div>
      <AsyncContent
        pending={active.isPending}
        error={active.error}
        retry={active.refetch}
      >
        {section === "runs" ? (
          <List
            items={runItems}
            empty="No dream has run yet."
            query={query}
            render={(run) => <RunCard key={run.id} run={run} />}
          />
        ) : section === "journal" ? (
          <List
            items={changeItems}
            empty="The Dreamer has not changed anything yet."
            query={query}
            render={(change) => <ChangeCard key={change.id} change={change} />}
          />
        ) : (
          <List
            items={recordItems}
            empty="No derived records yet."
            query={query}
            render={(record) => <RecordCard key={record.id} record={record} />}
          />
        )}
      </AsyncContent>
    </BrainSplit>
  );
}

function List<T>({
  items,
  empty,
  query,
  render,
}: {
  items: T[];
  empty: string;
  query: string;
  render: (item: T) => ReactNode;
}) {
  if (items.length > 0)
    return <ul className="brain-cards">{items.map(render)}</ul>;
  return query ? (
    <BrainEmptyNote>Nothing matches “{query}”.</BrainEmptyNote>
  ) : (
    <EmptyState title="Nothing here yet" description={empty} />
  );
}

const plural = (count: number, word: string) =>
  `${count} ${count === 1 ? word : `${word}s`}`;

function RunCard({ run }: { run: DreamRun }) {
  return (
    <li className="brain-card">
      <div className="brain-card-meta">
        <span className="brain-card-title">{triggerLabel(run.trigger)}</span>
        <span className="brain-run-status">
          <StatusDot status={runDot(run.status)} />
          {runStatusLabel(run.status)}
        </span>
        <time dateTime={run.startedAt}>{formatUpdated(run.startedAt)}</time>
      </div>
      <p className="brain-card-sub">
        {plural(run.observations, "observation")} ·{" "}
        {plural(run.operations, "change")} · {run.tokens.toLocaleString()}{" "}
        tokens
        {run.detail ? ` · ${run.detail}` : ""}
      </p>
    </li>
  );
}

function ChangeCard({ change }: { change: DreamChange }) {
  return (
    <li className="brain-card">
      <div className="brain-card-meta">
        <Badge variant="outline">{change.operation.replace(/_/g, " ")}</Badge>
        <Badge variant="secondary">
          {change.undoneAt ? "undone" : change.status}
        </Badge>
        <time dateTime={change.createdAt}>
          {formatUpdated(change.createdAt)}
        </time>
      </div>
      {change.text ? <p className="brain-card-text">{change.text}</p> : null}
      {change.gateReason ? (
        <p className="brain-card-sub">Gate: {change.gateReason}</p>
      ) : null}
      {change.reason ? (
        <p className="brain-card-sub">Reason: {change.reason}</p>
      ) : null}
    </li>
  );
}

function RecordCard({ record }: { record: DerivedRecord }) {
  return (
    <li className="brain-card">
      <div className="brain-card-meta">
        <Badge variant="outline">{kindLabel(record.kind)}</Badge>
        <Badge variant="secondary">{statusLabel(record.status)}</Badge>
        {record.attribute ? (
          <Badge variant="outline">{record.attribute}</Badge>
        ) : null}
        <span>
          {tierLabel(record.tier)} · v{record.version}
        </span>
        <time dateTime={record.updatedAt}>
          {formatUpdated(record.updatedAt)}
        </time>
      </div>
      <p className="brain-card-text">{record.text}</p>
    </li>
  );
}
