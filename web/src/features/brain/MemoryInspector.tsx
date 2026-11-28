import { MessageSquareQuote, Moon } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import type { BrainChange, DerivedRecord, MemoryFile } from "./api";
import {
  actionLabel,
  actorLabel,
  fileMeta,
  formatDay,
  formatUpdated,
  kindLabel,
  recordHistory,
  shortName,
  statusLabel,
  tierLabel,
  verdictLabel,
} from "./brain-model";
import {
  BrainAvatar,
  BrainEmptyNote,
  BrainFacts,
  BrainHeading,
  BrainStats,
} from "./BrainLayout";

function sourceCount(record: DerivedRecord) {
  const count = record.evidence.length;
  return `${count} ${count === 1 ? "observation" : "observations"}`;
}

export function RecordInspector({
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
      <div className="flex min-h-7 flex-wrap items-center gap-2 pr-8">
        <span className="brain-kind">
          <i className="brain-key" data-kind={record.kind} aria-hidden="true" />
          {label}
        </span>
        {record.status !== "active" ? (
          <Badge variant="secondary">{statusLabel(record.status)}</Badge>
        ) : null}
      </div>
      <p className="text-lg font-medium break-words">{record.text}</p>
      {record.qualifiers.length > 0 ? (
        <ul
          className="flex list-disc flex-col gap-1 pl-4 text-muted-foreground"
          aria-label="Qualifiers"
        >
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
        <ol className="flex flex-col">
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
                className="ml-auto flex-none pl-2 font-mono text-xs text-subtle-foreground tabular-nums"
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
              value: <span className="font-mono text-xs">{record.id}</span>,
            },
          ]}
        />
      </section>
    </>
  );
}

export function NoteInspector({ file }: { file: MemoryFile }) {
  const core = file.name === "MEMORY.md";
  return (
    <>
      <div className="flex min-h-7 flex-wrap items-center gap-2 pr-8">
        <span className="brain-kind">
          <i className="brain-key" data-kind="notes" aria-hidden="true" />
          {core ? "Core memory" : "Daily note"}
        </span>
      </div>
      <p className="font-mono text-lg font-medium break-words">
        {shortName(file)}
      </p>
      <p className="text-subtle-foreground">{fileMeta(file)}</p>
      {file.content.trim() ? (
        <pre className="max-h-[60dvh] overflow-auto rounded-lg bg-surface-sunken p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words">
          {file.content}
        </pre>
      ) : (
        <BrainEmptyNote>This note is empty.</BrainEmptyNote>
      )}
    </>
  );
}
