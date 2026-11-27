import type { ReactNode } from "react";
import { GitBranch, Plus, Sparkles } from "lucide-react";
import { Link } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import type { Agent } from "@/features/agents/api";
import { BOARD_COLUMNS, type BotTask } from "@/features/board/api";
import type { BuildRepo, BuildSession, BuildTaskCounts } from "./api";
import {
  botName,
  clockTime,
  repoNameFromPath,
  statusBadgeVariant,
  statusLabel,
} from "./buildMeta";

const countKey: Record<
  (typeof BOARD_COLUMNS)[number]["id"],
  keyof BuildTaskCounts
> = {
  backlog: "backlog",
  in_progress: "inProgress",
  review: "review",
  blocked: "blocked",
  done: "done",
};

export type RepoDraft = { path: string; name: string };

/** The right column: what the session is, where it runs, its tasks and the team. */
export function BuildInspector({
  session,
  tasks,
  repos,
  agents,
  agentsById,
  addRepoOpen,
  onToggleAddRepo,
  repoDraft,
  onRepoDraftChange,
  onSaveRepo,
  savingRepo,
  hasStarterRoles,
  onBootstrap,
  bootstrapping,
}: {
  session?: BuildSession;
  tasks: BotTask[];
  repos: BuildRepo[];
  agents: Agent[];
  agentsById: ReadonlyMap<string, Agent>;
  addRepoOpen: boolean;
  onToggleAddRepo: (open: boolean) => void;
  repoDraft: RepoDraft;
  onRepoDraftChange: (next: Partial<RepoDraft>) => void;
  onSaveRepo: () => void;
  savingRepo: boolean;
  hasStarterRoles: boolean;
  onBootstrap: () => void;
  bootstrapping: boolean;
}) {
  return (
    <div className="flex flex-col gap-5 p-4">
      <div className="flex flex-col gap-1 px-0.5">
        <h2 className="text-lg font-medium text-foreground">
          {session ? session.title : "Session Inspector"}
        </h2>
        {session ? (
          <div className="flex flex-wrap items-center gap-1.5 text-xs text-subtle-foreground">
            <Badge variant={statusBadgeVariant(session.status)}>
              {statusLabel(session.status)}
            </Badge>
            <span>{repoNameFromPath(session.repoPath)}</span>
            <span aria-hidden="true">·</span>
            <time dateTime={session.createdAt} className="font-mono">
              {clockTime(session.createdAt)}
            </time>
          </div>
        ) : (
          <p className="text-sm text-muted-foreground">
            Select or start a session to see its repository, tasks and team.
          </p>
        )}
      </div>

      <InspectorSection
        label="Repository & Branch"
        action={
          <Button
            type="button"
            size="xs"
            variant="ghost"
            aria-expanded={addRepoOpen}
            onClick={() => onToggleAddRepo(!addRepoOpen)}
          >
            <Plus />
            Add repo
          </Button>
        }
      >
        {addRepoOpen ? (
          <div className="flex flex-col gap-2 p-1.5">
            <Input
              aria-label="Repository filesystem path"
              placeholder="/path/to/git/repo"
              value={repoDraft.path}
              onChange={(event) =>
                onRepoDraftChange({ path: event.target.value })
              }
            />
            <Input
              aria-label="Repository display name"
              placeholder="Display name (optional)"
              value={repoDraft.name}
              onChange={(event) =>
                onRepoDraftChange({ name: event.target.value })
              }
            />
            <div className="flex justify-end gap-1.5">
              <Button
                type="button"
                size="sm"
                variant="ghost"
                onClick={() => onToggleAddRepo(false)}
              >
                Cancel
              </Button>
              <Button
                type="button"
                size="sm"
                variant="secondary"
                disabled={!repoDraft.path.trim() || savingRepo}
                onClick={onSaveRepo}
              >
                Save repo
              </Button>
            </div>
          </div>
        ) : null}
        {session ? (
          <>
            <Row>
              <span className="min-w-0 flex-1 font-mono text-xs break-all text-foreground">
                {session.repoPath}
              </span>
            </Row>
            <Row>
              <span className="flex-1 text-muted-foreground">Base</span>
              <span className="font-mono text-xs text-foreground">
                {session.baseBranch}
              </span>
            </Row>
            {session.branchName ? (
              <Row>
                <span className="text-muted-foreground">Branch</span>
                <span className="flex min-w-0 flex-1 items-center justify-end gap-1 font-mono text-xs text-foreground">
                  <GitBranch
                    className="size-3 shrink-0 text-icon"
                    aria-hidden="true"
                  />
                  <span className="truncate" title={session.branchName}>
                    {session.branchName}
                  </span>
                </span>
              </Row>
            ) : null}
          </>
        ) : repos.length > 0 ? (
          repos.map((repo) => (
            <Row key={repo.id}>
              <span className="min-w-0 flex-1 truncate text-foreground">
                {repo.name}
              </span>
              <span className="font-mono text-xs text-subtle-foreground">
                {repo.defaultBranch}
              </span>
            </Row>
          ))
        ) : (
          <Row>
            <span className="text-muted-foreground">
              No repositories registered yet. The default workspace is used
              until you add one.
            </span>
          </Row>
        )}
      </InspectorSection>

      <InspectorSection
        label="Session Tasks"
        action={
          <Button
            size="xs"
            variant="ghost"
            nativeButton={false}
            render={<Link to="/board" />}
          >
            Open Board
          </Button>
        }
      >
        {session ? (
          <>
            <dl
              aria-label="Task counts"
              className="flex flex-wrap gap-1 px-1.5 pt-1.5 pb-1"
            >
              {BOARD_COLUMNS.map((column) => (
                <div
                  key={column.id}
                  className="flex items-center gap-1.5 rounded-md bg-background px-2 py-1 text-xs"
                >
                  <dt className="text-subtle-foreground">{column.label}</dt>
                  <dd className="font-mono text-foreground">
                    {session.taskCounts[countKey[column.id]]}
                  </dd>
                </div>
              ))}
            </dl>
            {tasks.length === 0 ? (
              <Row>
                <span className="text-muted-foreground">
                  No tasks created for this session yet.
                </span>
              </Row>
            ) : (
              tasks.map((task) => (
                <Row key={task.id}>
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span className="truncate text-foreground">
                      {task.title}
                    </span>
                    <span className="text-xs text-subtle-foreground">
                      {BOARD_COLUMNS.find((column) => column.id === task.status)
                        ?.label ?? task.status}
                      {task.assignedAgent
                        ? ` · ${botName(task.assignedAgent, agentsById)}`
                        : ""}
                    </span>
                  </span>
                  {task.assignedAgent ? (
                    <AgentAvatar
                      id={task.assignedAgent}
                      name={botName(task.assignedAgent, agentsById)}
                      avatar={agentsById.get(task.assignedAgent)?.avatar}
                      size={20}
                    />
                  ) : null}
                </Row>
              ))
            )}
          </>
        ) : (
          <Row>
            <span className="text-muted-foreground">
              Select or create a session to see the tasks the team split it
              into.
            </span>
          </Row>
        )}
      </InspectorSection>

      <InspectorSection
        label="Build Team"
        action={
          !hasStarterRoles ? (
            <Button
              type="button"
              size="xs"
              variant="secondary"
              disabled={bootstrapping}
              onClick={onBootstrap}
            >
              <Sparkles />
              Create starter Build team
            </Button>
          ) : null
        }
      >
        {agents.length === 0 ? (
          <Row>
            <span className="text-muted-foreground">
              No bots configured yet. Create the starter Build team to add
              build-architect, build-engineer and build-reviewer.
            </span>
          </Row>
        ) : (
          agents.map((agent) => (
            <Row key={agent.id}>
              <AgentAvatar
                id={agent.id}
                name={agent.name}
                avatar={agent.avatar}
                size={24}
              />
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="flex items-center gap-1.5">
                  <span className="truncate text-foreground">{agent.name}</span>
                  {agent.id.startsWith("build-") ? (
                    <Badge variant="secondary">Build</Badge>
                  ) : null}
                </span>
                {agent.owns ? (
                  <span className="line-clamp-2 text-xs text-subtle-foreground">
                    {agent.owns}
                  </span>
                ) : null}
              </span>
            </Row>
          ))
        )}
      </InspectorSection>
    </div>
  );
}

/** A label outside, rows inside one grey card, no dividers. */
function InspectorSection({
  label,
  action,
  children,
}: {
  label: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section aria-label={label} className="flex flex-col gap-1.5">
      <div className="flex min-h-6 items-center gap-2 px-0.5">
        <h3 className="flex-1 text-sm text-subtle-foreground">{label}</h3>
        {action}
      </div>
      <div className="flex flex-col rounded-xl bg-item py-1">{children}</div>
    </section>
  );
}

function Row({ children }: { children: ReactNode }) {
  return (
    <div className="flex min-h-9 items-center gap-2.5 px-3 py-1.5 text-sm">
      {children}
    </div>
  );
}
