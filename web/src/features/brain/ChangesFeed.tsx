import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Undo2 } from "lucide-react";
import { ErrorNotice } from "@/components/AsyncContent";
import { ApiError } from "@/lib/http";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { brainKeys, dreamsApi, type BrainChange, type UndoReason } from "./api";
import {
  actionLabel,
  actorLabel,
  changeKindLabel,
  formatUpdated,
  formatWhen,
  undoReasons,
} from "./brain-model";
import { BrainAvatar } from "./BrainLayout";

/** Brain's changelog: what the bots added, edited, retired and deleted. */
export function ChangesFeed({
  changes,
  label = "Recent changes",
  showKind = true,
  canUndo = true,
  onSelect,
  selectable,
}: {
  changes: BrainChange[];
  label?: string;
  showKind?: boolean;
  /** Off where the tab is view-only; Undo then lives in the Memory tab's feed. */
  canUndo?: boolean;
  onSelect?: (change: BrainChange) => void;
  /** Whether a row's record can still be opened; deleted records cannot. */
  selectable?: (change: BrainChange) => boolean;
}) {
  return (
    <ul className="brain-feed" aria-label={label}>
      {changes.map((change) => (
        <ChangeRow
          key={`${change.actor}:${change.id}`}
          change={change}
          showKind={showKind}
          canUndo={canUndo}
          onSelect={
            onSelect && (!selectable || selectable(change))
              ? onSelect
              : undefined
          }
        />
      ))}
    </ul>
  );
}

function ChangeRow({
  change,
  showKind,
  canUndo,
  onSelect,
}: {
  change: BrainChange;
  showKind: boolean;
  canUndo: boolean;
  onSelect?: (change: BrainChange) => void;
}) {
  const undo = useUndo(change);
  const text = change.text || change.originalText || "";
  const struck =
    change.action === "deleted" || change.action === "retired"
      ? text
      : change.previousText;
  const shown =
    change.action === "deleted" || change.action === "retired" ? "" : text;
  const body = (
    <>
      {struck ? <s className="text-subtle-foreground">{struck}</s> : null}
      {struck && shown ? " " : null}
      {shown}
    </>
  );
  const select =
    onSelect && change.recordId ? () => onSelect(change) : undefined;
  return (
    <li
      className="brain-feed-row"
      data-undone={change.undoneAt ? "" : undefined}
    >
      <span
        className="text-xs font-medium text-muted-foreground"
        data-action={change.action}
      >
        {actionLabel(change.action)}
      </span>
      <BrainAvatar name={actorLabel(change.actor)} />
      {select ? (
        <button
          type="button"
          className="brain-feed-text"
          onClick={select}
          title={text}
        >
          {body}
        </button>
      ) : (
        <span className="brain-feed-text" title={text}>
          {body}
        </span>
      )}
      <span className="flex items-center gap-2 font-mono text-xs whitespace-nowrap text-subtle-foreground tabular-nums">
        {change.attribute ? (
          <span className="brain-feed-attr">{change.attribute}</span>
        ) : null}
        {showKind ? (
          <span className="brain-feed-kind">
            {changeKindLabel(change.kind)}
          </span>
        ) : null}
        {change.undoneAt ? (
          <span className="brain-feed-kind" data-state="undone">
            Undone
          </span>
        ) : null}
        <time dateTime={change.at} title={formatUpdated(change.at)}>
          {formatWhen(change.at)}
        </time>
      </span>
      <span className="flex justify-end">
        {canUndo && change.undoable && !change.undoneAt ? (
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-label={`Undo: ${text}`}
                  disabled={undo.isPending}
                />
              }
            >
              <Undo2 />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {undoReasons.map((reason) => (
                <DropdownMenuItem
                  key={reason.value}
                  onClick={() => undo.mutate(reason.value)}
                >
                  {reason.label}
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        ) : null}
      </span>
      {undo.error ? (
        <div className="brain-feed-error">
          <ErrorNotice error={undoError(undo.error)} />
        </div>
      ) : null}
    </li>
  );
}

/** A 409 means the change can no longer be undone; say so before the server's reason. */
function undoError(error: Error) {
  if (error instanceof ApiError && error.status === 409)
    return new Error(
      `Can't undo this: ${error.message.replace(/^conflict:\s*/i, "")}`,
    );
  return error;
}

/** Undoes a change and refreshes everything it could have touched. */
function useUndo(change: BrainChange) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (reason: UndoReason) => dreamsApi.undo(change.id, reason),
    onSuccess: async () => {
      await Promise.all(
        [
          brainKeys.changes,
          brainKeys.dreamRecords,
          brainKeys.dreamJournal,
          brainKeys.pins,
        ].map((queryKey) => client.invalidateQueries({ queryKey })),
      );
    },
  });
}
