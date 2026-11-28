import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { brainKeys, dreamsApi, memoryNotesApi } from "./api";
import {
  actorLabel,
  changeActors,
  countKinds,
  filterChanges,
  filterRecords,
  kindLabel,
  matchesQuery,
  recordLearnedBy,
  showsNotes,
  sortRecords,
  type ActorFilter,
  type KindFilter,
  type RecordOrder,
  type StatusFilter,
} from "./brain-model";
import { BrainEmptyNote, BrainHeading, BrainSplit } from "./BrainLayout";
import { ChangesFeed } from "./ChangesFeed";
import { NoteInspector, RecordInspector } from "./MemoryInspector";
import { MemoryFilters, NoteRow, RecordRow } from "./MemoryRows";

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
    queryKey: brainKeys.memoryNotes,
    queryFn: ({ signal }) => memoryNotesApi.list(signal),
  });
  const [kind, setKind] = useState<KindFilter>("all");
  const [status, setStatus] = useState<StatusFilter>("live");
  const [actor, setActor] = useState<ActorFilter>("all");
  const [order, setOrder] = useState<RecordOrder>("recent");
  const [feedOpen, setFeedOpen] = useState(false);
  const [picked, setPicked] = useState<Picked>(null);

  const allRecords = records.data?.records ?? [];
  const allChanges = changes.data?.changes ?? [];
  const files = [
    ...(notes.data?.memory.exists ? [notes.data.memory] : []),
    ...(notes.data?.dailyFiles ?? []),
  ];
  const counts = countKinds(allRecords, status);
  const shown = sortRecords(
    filterRecords(allRecords, {
      kind,
      status,
      query,
      actor,
      changes: allChanges,
    }),
    order,
  );
  const showNotes = showsNotes(kind, status, actor);
  const shownNotes = showNotes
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
  const groups = (
    order === "used" && kind === "all"
      ? [{ kind: null, items: shown }]
      : (["memory", "guidance"] as const).map((value) => ({
          kind: value,
          items: shown.filter((item) => item.kind === value),
        }))
  ).filter((group) => group.items.length > 0);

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
        <MemoryFilters
          kind={kind}
          counts={counts}
          notesCount={files.length}
          actors={actors}
          actor={actor}
          order={order}
          status={status}
          onKindChange={setKind}
          onActorChange={setActor}
          onOrderChange={setOrder}
          onStatusToggle={() =>
            setStatus(status === "retired" ? "live" : "retired")
          }
        />

        {kind === "notes" ? null : (
          <section
            className="flex flex-col gap-2"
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
                    {feedOpen ? "Show fewer" : "View all"}
                  </Button>
                ) : null
              }
            />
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
          {groups.length > 0 || shownNotes.length > 0 ? (
            <div className="brain-cols" aria-hidden="true">
              <span />
              <span>{status === "live" ? "Memory" : "Retired"}</span>
              <span>Learned from</span>
              <span>Learned by</span>
              <span className="text-right">Used</span>
            </div>
          ) : null}
          {groups.map((group) => (
            <section key={group.kind} className="flex flex-col gap-1">
              {group.kind ? (
                <BrainHeading
                  level={3}
                  title={kindLabel(group.kind)}
                  count={group.items.length}
                  marker={group.kind}
                />
              ) : null}
              <ul className="flex flex-col gap-1">
                {group.items.map((item) => (
                  <li key={item.id}>
                    <RecordRow
                      record={item}
                      learner={actorLabel(recordLearnedBy(item.id, allChanges))}
                      selected={record?.id === item.id}
                      onSelect={() => setPicked({ record: item.id })}
                    />
                  </li>
                ))}
              </ul>
            </section>
          ))}
          {shownNotes.length > 0 ? (
            <section className="flex flex-col gap-1">
              <BrainHeading
                level={3}
                title="Notes"
                count={shownNotes.length}
                marker="notes"
                note="MEMORY.md and daily notes"
              />
              <ul className="flex flex-col gap-1">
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
          {notes.error && showNotes ? (
            <BrainEmptyNote>
              Unable to load MEMORY.md and daily notes.
            </BrainEmptyNote>
          ) : null}
          {groups.length === 0 && shownNotes.length === 0 ? (
            query || actor !== "all" ? (
              <BrainEmptyNote>
                {query ? `No memories match “${query}”.` : "No memories match."}
              </BrainEmptyNote>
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
