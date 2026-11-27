import type { ReactNode } from "react";
import { GitBranch } from "lucide-react";
import { Link } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import type { Agent } from "@/features/agents/api";
import { BOARD_COLUMNS, type BotTask } from "@/features/board/api";
import type { BuildSession, BuildTaskCounts } from "./api";
import {
  botName,
  clockTime,
  repoNameFromPath,
  statusBadgeVariant,
  statusLabel,
} from "./buildMeta";
import { InspectorRow as Row, InspectorSection } from "./InspectorSection";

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

/** The right column: what the session is, its project, where it runs and its tasks. */
export function BuildInspector({
  session,
  tasks,
  agentsById,
  children,
}: {
  session?: BuildSession;
  tasks: BotTask[];
  agentsById: ReadonlyMap<string, Agent>;
  /** The project's settings and bots. */
  children?: ReactNode;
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
            <span>
              {session.projectName ?? repoNameFromPath(session.repoPath)}
            </span>
            <span aria-hidden="true">·</span>
            <time dateTime={session.createdAt} className="font-mono">
              {clockTime(session.createdAt)}
            </time>
          </div>
        ) : (
          <p className="text-sm text-muted-foreground">
            Select or start a session to see its branch, tasks and team.
          </p>
        )}
      </div>

      {children}

      {session ? (
        <InspectorSection label="Session Branch">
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
        </InspectorSection>
      ) : null}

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
    </div>
  );
}
