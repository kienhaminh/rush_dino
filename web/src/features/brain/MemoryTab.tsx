import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { CalendarDays, FileText, MessageSquareQuote, Moon } from "lucide-react";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import {
  brainKeys,
  dreamsApi,
  soulMemoryApi,
  type BrainChange,
  type DerivedRecord,
  type MemoryFile,
} from "./api";
import {
  actionLabel,
  actorLabel,
  changeActors,
  countKinds,
  fileMeta,
  filterChanges,
  filterRecords,
  formatDay,
  formatUpdated,
  kindLabel,
  matchesQuery,
  recordHistory,
  shortName,
  statusLabel,
  tierLabel,
  verdictLabel,
  type ActorFilter,
  type KindFilter,
  type StatusFilter,
} from "./brain-model";
import {
  BrainAvatar,
  BrainEmptyNote,
  BrainFacts,
  BrainHeading,
  BrainSplit,
  BrainStats,
  UsageMeter,
} from "./BrainLayout";
import { ChangesFeed } from "./ChangesFeed";

const feedPreview = 3;

type Picked = { record: string } | { note: string } | null;

export function MemoryTab({ query }: { query: string }) {
  const records = useQuery({
    queryKey: brainKeys.dreamRecords,
    queryFn: ({ signal }) => dreamsApi.records(signal),
  });
  const changes = useQuery({
    queryKey: brainKeys.changes,
    queryFn: ({ signal }) => dreamsApi.changes(signal),
  });
  const notes = useQuery({
    queryKey: brainKeys.soulMemory,
    queryFn: ({ signal }) => soulMemoryApi.state(signal),
  });
  const [kind, setKind] = useState<KindFilter>("all");
  const [status, setStatus] = useState<StatusFilter>("live");
  const [actor, setActor] = useState<ActorFilter>("all");
  const [feedOpen, setFeedOpen] = useState(false);
  const [picked, setPicked] = useState<Picked>(null);

  const allRecords = records.data?.records ?? [];
  const allChanges = changes.data?.changes ?? [];
  const files = [
    ...(notes.data?.memory.exists ? [notes.data.memory] : []),
    ...(notes.data?.dailyFiles ?? []),
  ];
  const counts = countKinds(allRecords, status);
  const shown =
    kind === "notes" ? [] : filterRecords(allRecords, { kind, status, query });
  const shownNotes =
    status === "live" && (kind === "all" || kind === "notes")
      ? files.filter((file) => matchesQuery(query, file.name, file.content))
      : [];
  const feed = filterChanges(allChanges, {
    kinds: kind === "memory" || kind === "guidance" ? [kind] : undefined,
    actor,
    query,
  });
  const actors = changeActors(allChanges);

  const record =
    picked && "record" in picked
      ? allRecords.find((item) => item.id === picked.record)
      : undefined;
  const note =
    picked && "note" in picked
      ? files.find((file) => file.name === picked.note)
      : undefined;
  const groups: { kind: "memory" | "guidance"; items: DerivedRecord[] }[] = (
    ["memory", "guidance"] as const
  )
    .map((value) => ({
      kind: value,
      items: shown.filter((item) => item.kind === value),
    }))
    .filter((group) => group.items.length > 0);

  return (
    <AsyncContent
      pending={records.isPending}
      error={records.error}
      retry={records.refetch}
      pendingTitle="Loading memory…"
      errorTitle="Unable to load memory"
    >
      <BrainSplit
        label="Memories"
        inspectorLabel={note ? "Note details" : "Memory details"}
        onClose={() => setPicked(null)}
        inspector={
          record ? (
            <RecordInspector record={record} changes={allChanges} />
          ) : note ? (
            <NoteInspector file={note} />
          ) : null
        }
      >
        <div className="brain-filters">
          <ToggleGroup
            size="sm"
            value={[kind]}
            aria-label="Kind"
            onValueChange={(values) => {
              const next = values[0] as KindFilter | undefined;
              if (next) setKind(next);
            }}
          >
            <ToggleGroupItem value="all">
              All <span className="brain-count">{counts.all}</span>
            </ToggleGroupItem>
            <ToggleGroupItem value="memory">
              <i className="brain-key" data-kind="memory" aria-hidden="true" />
              Memory <span className="brain-count">{counts.memory}</span>
            </ToggleGroupItem>
            <ToggleGroupItem value="guidance">
              <i
                className="brain-key"
                data-kind="guidance"
                aria-hidden="true"
              />
              Guidance <span className="brain-count">{counts.guidance}</span>
            </ToggleGroupItem>
            <ToggleGroupItem value="notes">
              <i className="brain-key" data-kind="notes" aria-hidden="true" />
              Notes <span className="brain-count">{files.length}</span>
            </ToggleGroupItem>
          </ToggleGroup>
          <span className="brain-filters-end">
            <ToggleGroup
              variant="segmented"
              size="sm"
              value={[status]}
              aria-label="Status"
              onValueChange={(values) => {
                const next = values[0] as StatusFilter | undefined;
                if (next) setStatus(next);
              }}
            >
              <ToggleGroupItem value="live">In use</ToggleGroupItem>
              <ToggleGroupItem value="retired">Retired</ToggleGroupItem>
            </ToggleGroup>
          </span>
        </div>

        {kind === "notes" ? null : (
          <section
            className="brain-block"
            aria-label="Recent changes by the bots"
          >
            <BrainHeading
              title="Recent changes"
              note="· the bots keep Brain up to date"
              action={
                feed.length > feedPreview ? (
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    aria-expanded={feedOpen}
                    onClick={() => setFeedOpen((open) => !open)}
                  >
                    {feedOpen ? "Show fewer" : `View all ${feed.length}`}
                  </Button>
                ) : null
              }
            />
            {actors.length > 1 ? (
              <div className="brain-by">
                <span className="brain-note">Learned by</span>
                <ToggleGroup
                  size="sm"
                  value={[actor]}
                  aria-label="Learned by"
                  onValueChange={(values) => {
                    const next = values[0] as ActorFilter | undefined;
                    if (next) setActor(next);
                  }}
                >
                  <ToggleGroupItem value="all">Anyone</ToggleGroupItem>
                  {actors.map((value) => (
                    <ToggleGroupItem key={value} value={value}>
                      <BrainAvatar name={actorLabel(value)} />
                      {actorLabel(value)}
                    </ToggleGroupItem>
                  ))}
                </ToggleGroup>
              </div>
            ) : null}
            {changes.error ? (
              <BrainEmptyNote>Unable to load recent changes.</BrainEmptyNote>
            ) : changes.isPending ? (
              <BrainEmptyNote>Loading recent changes…</BrainEmptyNote>
            ) : feed.length === 0 ? (
              <BrainEmptyNote>
                {allChanges.length === 0
                  ? "Nothing has changed yet. The Dreamer writes here after a dream."
                  : "No changes match."}
              </BrainEmptyNote>
            ) : (
              <ChangesFeed
                changes={feedOpen ? feed : feed.slice(0, feedPreview)}
                onSelect={(change) =>
                  change.recordId && setPicked({ record: change.recordId })
                }
                selectable={(change) =>
                  allRecords.some((item) => item.id === change.recordId)
                }
              />
            )}
          </section>
        )}

        <div className="brain-list">
          {groups.length > 0 ? (
            <div className="brain-cols" aria-hidden="true">
              <span />
              <span>{status === "live" ? "Memory" : "Retired"}</span>
              <span>Learned from</span>
              <span>Kept as</span>
              <span className="brain-cols-end">Used</span>
            </div>
          ) : null}
          {groups.map((group) => (
            <section key={group.kind} className="brain-group">
              <BrainHeading
                level={3}
                title={kindLabel(group.kind)}
                count={group.items.length}
                marker={group.kind}
              />
              <ul className="brain-rows">
                {group.items.map((item) => (
                  <li key={item.id}>
                    <RecordRow
                      record={item}
                      selected={record?.id === item.id}
                      onSelect={() => setPicked({ record: item.id })}
                    />
                  </li>
                ))}
              </ul>
            </section>
          ))}
          {shownNotes.length > 0 ? (
            <section className="brain-group">
              <BrainHeading
                level={3}
                title="Notes"
                count={shownNotes.length}
                marker="notes"
                note="MEMORY.md and daily notes"
              />
              <ul className="brain-rows">
                {shownNotes.map((file) => (
                  <li key={file.name}>
                    <NoteRow
                      file={file}
                      selected={note?.name === file.name}
                      onSelect={() => setPicked({ note: file.name })}
                    />
                  </li>
                ))}
              </ul>
            </section>
          ) : null}
          {notes.error &&
          status === "live" &&
          kind !== "memory" &&
          kind !== "guidance" ? (
            <BrainEmptyNote>
              Unable to load MEMORY.md and daily notes.
            </BrainEmptyNote>
          ) : null}
          {groups.length === 0 && shownNotes.length === 0 ? (
            query ? (
              <BrainEmptyNote>No memories match “{query}”.</BrainEmptyNote>
            ) : status === "retired" ? (
              <BrainEmptyNote>Nothing has been retired.</BrainEmptyNote>
            ) : (
              <EmptyState
                title="No memory yet"
                description="The Dreamer learns from your conversations and writes what it learns here."
              />
            )
          ) : null}
        </div>
      </BrainSplit>
    </AsyncContent>
  );
}

function sourceCount(record: DerivedRecord) {
  const count = record.evidence.length;
  return `${count} ${count === 1 ? "observation" : "observations"}`;
}

function RecordRow({
  record,
  selected,
  onSelect,
}: {
  record: DerivedRecord;
  selected: boolean;
  onSelect: () => void;
}) {
  const uses = record.effect?.opportunities;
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
        <span>{sourceCount(record)}</span>
      </span>
      <span className="brain-row-meta">{tierLabel(record.tier)}</span>
      <span className="brain-row-use">
        {uses === undefined ? (
          <span className="brain-note">—</span>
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

function NoteRow({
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
      <span className="brain-row-text brain-mono">{shortName(file)}</span>
      <span className="brain-row-meta">
        {core ? (
          <FileText aria-hidden="true" />
        ) : (
          <CalendarDays aria-hidden="true" />
        )}
        <span>{core ? "Core memory" : "Daily note"}</span>
      </span>
      <span className="brain-row-meta">
        {file.lineCount} {file.lineCount === 1 ? "line" : "lines"}
      </span>
      <span className="brain-row-use">
        {file.updatedAt ? formatDay(file.updatedAt) : ""}
      </span>
    </button>
  );
}

function RecordInspector({
  record,
  changes,
}: {
  record: DerivedRecord;
  changes: BrainChange[];
}) {
  const history = recordHistory(record.id, changes);
  const effect = record.effect;
  const followed =
    effect && effect.opportunities > 0
      ? `${Math.round((effect.complied / effect.opportunities) * 100)}%`
      : "—";
  const label = [kindLabel(record.kind), record.subject, record.attribute]
    .filter(Boolean)
    .join(" · ");
  return (
    <>
      <div className="brain-inspector-head">
        <span className="brain-kind">
          <i className="brain-key" data-kind={record.kind} aria-hidden="true" />
          {label}
        </span>
        {record.status !== "active" ? (
          <Badge variant="secondary">{statusLabel(record.status)}</Badge>
        ) : null}
      </div>
      <p className="brain-quote">{record.text}</p>
      {record.qualifiers.length > 0 ? (
        <ul className="brain-qualifiers" aria-label="Qualifiers">
          {record.qualifiers.map((qualifier) => (
            <li key={qualifier}>{qualifier}</li>
          ))}
        </ul>
      ) : null}
      {effect ? (
        <BrainStats
          items={[
            { label: "Used", value: `${effect.opportunities} times` },
            { label: "Followed", value: followed },
            { label: "Learned", value: formatDay(record.createdAt) },
          ]}
        />
      ) : (
        <BrainStats
          items={[
            { label: "Learned", value: formatDay(record.createdAt) },
            { label: "Updated", value: formatDay(record.updatedAt) },
            { label: "Version", value: `v${record.version}` },
          ]}
        />
      )}
      {effect ? (
        <section className="brain-sub">
          <BrainHeading level={3} title="How it is doing" />
          <BrainFacts
            items={[
              {
                label: "Verdict",
                value: (
                  <Badge
                    variant={
                      effect.verdict === "harmful"
                        ? "destructive"
                        : effect.verdict === "low_compliance"
                          ? "attention"
                          : "secondary"
                    }
                  >
                    {verdictLabel(effect.verdict)}
                  </Badge>
                ),
              },
              { label: "Harmed", value: String(effect.harmed) },
              { label: "Flagged", value: String(effect.flagged) },
            ]}
          />
        </section>
      ) : null}
      <section className="brain-sub">
        <BrainHeading level={3} title="Where it came from" />
        <ol className="brain-trail">
          <li className="brain-trail-step">
            <span className="brain-trail-icon" aria-hidden="true">
              <MessageSquareQuote />
            </span>
            <span>Backed by {sourceCount(record)}</span>
          </li>
          {history.map((change) => (
            <li key={change.id} className="brain-trail-step">
              {change.dreamId ? (
                <span className="brain-trail-icon" aria-hidden="true">
                  <Moon />
                </span>
              ) : (
                <BrainAvatar name={actorLabel(change.actor)} />
              )}
              <span>
                <b>{actorLabel(change.actor)}</b>{" "}
                {actionLabel(change.action).toLowerCase()} it
                {change.operation !== change.action &&
                !["add", "delete", "retire"].includes(change.operation)
                  ? ` (${change.operation.replace(/_/g, " ")})`
                  : ""}
                {change.undoneAt ? " · undone" : ""}
              </span>
              <time
                className="brain-trail-time"
                dateTime={change.at}
                title={formatUpdated(change.at)}
              >
                {formatDay(change.at)}
              </time>
            </li>
          ))}
        </ol>
      </section>
      <section className="brain-sub">
        <BrainHeading level={3} title="Who can use it" />
        <BrainFacts
          items={[
            { label: "Scope", value: record.claimScope },
            { label: "Target", value: record.target },
            { label: "When", value: record.conditions },
            { label: "Issue", value: record.issue },
            { label: "Kept as", value: tierLabel(record.tier) },
            {
              label: "Id",
              value: <span className="brain-mono">{record.id}</span>,
            },
          ]}
        />
      </section>
    </>
  );
}

function NoteInspector({ file }: { file: MemoryFile }) {
  const core = file.name === "MEMORY.md";
  return (
    <>
      <div className="brain-inspector-head">
        <span className="brain-kind">
          <i className="brain-key" data-kind="notes" aria-hidden="true" />
          {core ? "Core memory" : "Daily note"}
        </span>
      </div>
      <p className="brain-quote brain-mono">{shortName(file)}</p>
      <p className="brain-note">{fileMeta(file)}</p>
      {file.content.trim() ? (
        <pre className="brain-file">{file.content}</pre>
      ) : (
        <BrainEmptyNote>This note is empty.</BrainEmptyNote>
      )}
    </>
  );
}
