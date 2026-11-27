import { useMemo } from "react";
import { FolderGit2, GitBranch, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { StatusDot } from "@/components/ui/status-dot";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { BuildExecutionMode, BuildRepo, BuildSession } from "./api";
import { ModeSwitch } from "./ModeSwitch";
import { cn } from "@/lib/utils";
import { repoNameFromPath, statusLabel, statusTone } from "./buildMeta";

export type NewSessionDraft = {
  title: string;
  repoId: string;
  repoPath: string;
  mode: BuildExecutionMode;
};

/** The left column: "New build", its form, and the sessions grouped by repository. */
export function BuildSessionList({
  sessions,
  repos,
  activeSessionId,
  onSelectSession,
  formOpen,
  onToggleForm,
  draft,
  onDraftChange,
  onCreate,
  creating,
  showHeading = true,
}: {
  sessions: BuildSession[];
  repos: BuildRepo[];
  activeSessionId?: string;
  onSelectSession: (id: string) => void;
  formOpen: boolean;
  onToggleForm: (open: boolean) => void;
  draft: NewSessionDraft;
  onDraftChange: (next: Partial<NewSessionDraft>) => void;
  onCreate: () => void;
  creating: boolean;
  /** Off inside the mobile Sheet, whose title already says "Build Sessions". */
  showHeading?: boolean;
}) {
  const groups = useMemo(() => {
    const byKey = new Map<string, { name: string; items: BuildSession[] }>();
    for (const session of sessions) {
      const repo = session.repoId
        ? repos.find((item) => item.id === session.repoId)
        : undefined;
      const key = session.repoId ?? session.repoPath;
      const group = byKey.get(key) ?? {
        name: repo?.name ?? repoNameFromPath(session.repoPath),
        items: [],
      };
      group.items.push(session);
      byKey.set(key, group);
    }
    return [...byKey.entries()];
  }, [sessions, repos]);

  const repoItems = repos.map((repo) => ({
    value: repo.id,
    label: `${repo.name} (${repo.defaultBranch})`,
  }));

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-col gap-0.5 p-2">
        <Button
          type="button"
          variant="ghost"
          size="row"
          aria-expanded={formOpen}
          aria-controls="build-new-session"
          onClick={() => onToggleForm(!formOpen)}
        >
          <Plus />
          New build
        </Button>
      </div>

      {formOpen ? (
        <div
          id="build-new-session"
          className="mx-2 mb-2 flex flex-col gap-2 rounded-xl bg-item p-3"
        >
          <Input
            aria-label="Session title"
            placeholder="Feature or bugfix title…"
            value={draft.title}
            onChange={(event) => onDraftChange({ title: event.target.value })}
          />
          {repos.length > 0 ? (
            <Select
              items={repoItems}
              value={draft.repoId || repos[0]?.id || ""}
              onValueChange={(value) => {
                if (typeof value === "string") onDraftChange({ repoId: value });
              }}
            >
              <SelectTrigger aria-label="Select repository" className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup>
                  {repoItems.map((item) => (
                    <SelectItem key={item.value} value={item.value}>
                      {item.label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          ) : (
            <Input
              aria-label="Repository path"
              placeholder="Repo path (optional, defaults to workspace)"
              value={draft.repoPath}
              onChange={(event) =>
                onDraftChange({ repoPath: event.target.value })
              }
            />
          )}
          <ModeSwitch
            label="New session mode"
            mode={draft.mode}
            onChange={(mode) => onDraftChange({ mode })}
          />
          <div className="flex items-center justify-end gap-1.5">
            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={() => onToggleForm(false)}
            >
              Cancel
            </Button>
            <Button
              type="button"
              size="sm"
              variant="secondary"
              onClick={onCreate}
              disabled={creating}
            >
              Create session
            </Button>
          </div>
        </div>
      ) : null}

      {showHeading ? (
        <h2 className="flex h-7 shrink-0 items-center px-4 text-sm text-subtle-foreground">
          Build Sessions
        </h2>
      ) : null}
      <ScrollArea className="min-h-0 flex-1">
        <div className="flex flex-col gap-3 px-2 pb-3">
          {sessions.length === 0 ? (
            <p className="px-2 py-2 text-sm text-muted-foreground">
              No build sessions yet. Start one with New build or type a prompt
              in the composer.
            </p>
          ) : (
            groups.map(([key, group]) => (
              <section
                key={key}
                aria-label={group.name}
                className="flex flex-col gap-px"
              >
                <h3 className="flex h-7 items-center gap-2 px-2 text-sm font-medium text-foreground">
                  <FolderGit2
                    className="size-4 text-icon"
                    strokeWidth={1.75}
                    aria-hidden="true"
                  />
                  <span className="min-w-0 flex-1 truncate">{group.name}</span>
                  <span className="font-mono text-xs font-normal text-subtle-foreground">
                    {group.items.length}
                  </span>
                </h3>
                <ul className="flex flex-col gap-px">
                  {group.items.map((session) => (
                    <li key={session.id}>
                      <SessionRow
                        session={session}
                        selected={session.id === activeSessionId}
                        onSelect={() => onSelectSession(session.id)}
                      />
                    </li>
                  ))}
                </ul>
              </section>
            ))
          )}
        </div>
      </ScrollArea>
    </div>
  );
}

function SessionRow({
  session,
  selected,
  onSelect,
}: {
  session: BuildSession;
  selected: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onSelect}
      aria-current={selected ? "page" : undefined}
      className="flex w-full items-start gap-2 rounded-md py-1.5 pr-2 pl-8 text-left transition-colors duration-(--motion-press) outline-none hover:bg-muted focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring aria-[current=page]:bg-sidebar-accent"
    >
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="truncate text-sm text-foreground">
          {session.title}
        </span>
        <span className="flex min-w-0 items-center gap-1.5 text-xs text-subtle-foreground">
          <span className="shrink-0">{statusLabel(session.status)}</span>
          <span aria-hidden="true">·</span>
          <span className="shrink-0 font-mono">
            {session.taskCounts.done}/{session.taskCounts.total} tasks
          </span>
          {session.branchName ? (
            <span className="inline-flex min-w-0 items-center gap-1 font-mono">
              <GitBranch className="size-3 shrink-0" aria-hidden="true" />
              <span className="truncate">{session.branchName}</span>
            </span>
          ) : null}
        </span>
      </span>
      {/* A live state pulses (design.md Motion); the wrapper carries it. */}
      <span
        className={cn(
          "mt-1.5 flex",
          statusTone(session.status) === "running" &&
            "animate-live motion-reduce:animate-none",
        )}
      >
        <StatusDot status={statusTone(session.status)} />
      </span>
    </button>
  );
}
