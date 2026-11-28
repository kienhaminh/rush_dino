import type { ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import type { Agent } from "@/features/agents/api";
import { BOARD_COLUMNS, type BotTask } from "@/features/board/api";
import {
  buildApi,
  buildKeys,
  type BuildAgentMessage,
  type BuildSession,
  type BuildTaskCounts,
} from "./api";
import { BuildGitSections } from "./git/BuildGitSections";
import {
  botName,
  clockTime,
  diskSize,
  repoNameFromPath,
  sessionBotCount,
} from "./buildMeta";
import {
  InspectorRow as Row,
  InspectorSection,
  RowText,
} from "@/components/spaces/InspectorSection";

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

/** The session's own worktree and what it takes on disk, measured when shown. */
function WorktreeSection({ session }: { session: BuildSession }) {
  const disk = useQuery({
    queryKey: ["build", "session-disk", session.id],
    queryFn: () => buildApi.sessionDisk(session.id),
    staleTime: 60_000,
  });
  return (
    <InspectorSection label="Worktree">
      <Row>
        <span
          className="min-w-0 flex-1 truncate font-mono text-xs text-foreground"
          title={session.worktreePath ?? undefined}
        >
          {session.worktreePath}
        </span>
      </Row>
      <Row>
        <span className="flex-1 text-muted-foreground">On disk</span>
        <span className="font-mono text-xs text-foreground">
          {disk.data ? diskSize(disk.data.bytes) : disk.isError ? "—" : "…"}
        </span>
      </Row>
    </InspectorSection>
  );
}

/** How often the inspector rereads git and `gh` while it is open. */
const GIT_REFRESH_MS = 30_000;

/** The right column: the session's pull request, checks, reviews and changes, then its tasks and project. */
export function BuildInspector({
  session,
  tasks,
  teamMessages,
  agentsById,
  onOpenDiff,
  children,
}: {
  session?: BuildSession;
  tasks: BotTask[];
  teamMessages: BuildAgentMessage[];
  agentsById: ReadonlyMap<string, Agent>;
  /** Opens one changed file's diff in the side panel. */
  onOpenDiff?: (path: string) => void;
  /** The project's settings and bots. */
  children?: ReactNode;
}) {
  const gitQuery = useQuery({
    queryKey: buildKeys.sessionGit(session?.id ?? ""),
    queryFn: () => buildApi.getSessionGit(session?.id ?? ""),
    enabled: Boolean(session?.id),
    refetchInterval: GIT_REFRESH_MS,
  });
  const git = gitQuery.data?.changes ? gitQuery.data : undefined;
  const bots = sessionBotCount(tasks, teamMessages);

  return (
    <div className="flex flex-col gap-4 px-4 py-3.5">
      <div className="flex flex-col gap-0.5 px-0.5 pt-1">
        <h2 className="text-lg font-semibold text-foreground">
          {session ? session.title : "Session Inspector"}
        </h2>
        {session ? (
          <span className="text-xs leading-4 text-subtle-foreground tabular-nums">
            {session.projectName ?? repoNameFromPath(session.repoPath)}
            {" · "}
            {bots} {bots === 1 ? "bot" : "bots"}
            {" · "}
            <time dateTime={session.createdAt}>
              {clockTime(session.createdAt)}
            </time>
          </span>
        ) : (
          <p className="text-sm text-muted-foreground">
            Select or start a session to see its pull request, changes and
            tasks.
          </p>
        )}
      </div>

      {session ? (
        <BuildGitSections
          status={git}
          loading={gitQuery.isPending}
          branch={session.branchName}
          base={session.baseBranch}
          onOpenDiff={onOpenDiff}
        />
      ) : null}

      {session?.worktreePath ? <WorktreeSection session={session} /> : null}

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
              className="flex flex-wrap gap-x-3 gap-y-1 px-3 py-2 text-xs"
            >
              {BOARD_COLUMNS.map((column) => (
                <div key={column.id} className="flex items-center gap-1">
                  <dt className="text-subtle-foreground">{column.label}</dt>
                  <dd className="text-foreground tabular-nums">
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
                  <RowText
                    title={task.title}
                    titleHint={task.title}
                    meta={`${
                      BOARD_COLUMNS.find((column) => column.id === task.status)
                        ?.label ?? task.status
                    }${
                      task.assignedAgent
                        ? ` · ${botName(task.assignedAgent, agentsById)}`
                        : ""
                    }`}
                  />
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

      {children}
    </div>
  );
}
