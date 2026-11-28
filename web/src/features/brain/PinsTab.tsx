import { useQuery } from "@tanstack/react-query";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { brainKeys, dreamsApi, pinnedApi, type PinnedInstruction } from "./api";
import {
  deliveredChars,
  filterChanges,
  formatDay,
  formatUpdated,
  splitPins,
} from "./brain-model";
import { BrainEmptyNote, BrainHeading, BrainSplit } from "./BrainLayout";
import { ChangesFeed } from "./ChangesFeed";

/** Pinned instructions: the user's explicit rules, kept by the Dreamer. */
export function PinsTab({ query }: { query: string }) {
  const pins = useQuery({
    queryKey: brainKeys.pins,
    queryFn: ({ signal }) => pinnedApi.list(signal),
  });
  const changes = useQuery({
    queryKey: brainKeys.changes,
    queryFn: ({ signal }) => dreamsApi.changes(signal),
  });
  const all = pins.data?.pins ?? [];
  const budget = pins.data?.budgetChars ?? 0;
  const { active, superseded } = splitPins(all, query);
  const feed = filterChanges(changes.data?.changes ?? [], {
    kinds: ["pin"],
    query,
  });

  return (
    <AsyncContent
      pending={pins.isPending}
      error={pins.error}
      retry={pins.refetch}
      pendingTitle="Loading pins…"
      errorTitle="Unable to load pins"
    >
      <BrainSplit label="Rules and pins">
        <p className="max-w-[640px] text-muted-foreground">
          Your explicit instructions, in your own words. Tell Main to add or
          change one; the Dreamer keeps them tidy.
          {budget > 0
            ? ` ${deliveredChars(all)} of ${budget} characters reach the prompt.`
            : ""}
        </p>
        {feed.length > 0 ? (
          <section
            className="flex flex-col gap-2"
            aria-label="Recent pin changes"
          >
            <BrainHeading title="Recent changes" />
            <ChangesFeed
              changes={feed.slice(0, 5)}
              label="Recent pin changes"
              showKind={false}
              canUndo={false}
            />
          </section>
        ) : null}
        <section className="flex flex-col gap-1">
          <BrainHeading
            level={3}
            title="Pinned"
            count={active.length}
            marker="pin"
          />
          {active.length > 0 ? (
            <ul className="flex flex-col gap-1">
              {active.map((pin) => (
                <PinCard key={pin.id} pin={pin} />
              ))}
            </ul>
          ) : all.length === 0 ? (
            <EmptyState
              title="No pinned rules yet"
              description="When you give Main an explicit instruction, it is pinned here in your words."
            />
          ) : (
            <BrainEmptyNote>No pins match “{query}”.</BrainEmptyNote>
          )}
        </section>
        {superseded.length > 0 ? (
          <section className="flex flex-col gap-1">
            <BrainHeading
              level={3}
              title="Replaced"
              count={superseded.length}
              note="· a newer pin on the same subject took over"
            />
            <ul className="flex flex-col gap-1">
              {superseded.map((pin) => (
                <PinCard key={pin.id} pin={pin} />
              ))}
            </ul>
          </section>
        ) : null}
      </BrainSplit>
    </AsyncContent>
  );
}

function PinCard({ pin }: { pin: PinnedInstruction }) {
  return (
    <li
      className="flex flex-col gap-1 rounded-lg bg-item px-4 py-3"
      data-muted={pin.supersededBy ? "" : undefined}
    >
      <p
        className={
          pin.supersededBy
            ? "text-base whitespace-pre-wrap break-words text-muted-foreground"
            : "text-base whitespace-pre-wrap break-words"
        }
      >
        {pin.text}
      </p>
      <div className="flex flex-wrap items-center gap-2 font-mono text-xs text-subtle-foreground tabular-nums">
        {pin.subject || pin.attribute ? (
          <Badge variant="secondary">
            {[pin.subject, pin.attribute].filter(Boolean).join(" · ")}
          </Badge>
        ) : null}
        {pin.supersededBy ? null : (
          <Badge variant={pin.delivered ? "positive" : "attention"}>
            {pin.delivered ? "In prompt" : "Over budget, not sent"}
          </Badge>
        )}
        <time dateTime={pin.updatedAt} title={formatUpdated(pin.updatedAt)}>
          Updated {formatDay(pin.updatedAt)}
        </time>
      </div>
    </li>
  );
}
