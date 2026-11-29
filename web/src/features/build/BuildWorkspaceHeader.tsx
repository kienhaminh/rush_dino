import { FolderGit2, GitBranch } from "lucide-react";
import { QuietIcon } from "@/components/QuietIcon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { BuildRepo, BuildSession } from "./api";
import { statusBadgeVariant, statusLabel } from "./buildMeta";

export function BuildWorkspaceHeader({
  compact,
  panelOpen,
  canShowPanel,
  activeSession,
  activeProject,
  onOpenSessions,
  onShowPanel,
}: {
  compact: boolean;
  panelOpen: boolean;
  /** False on the new session screen, which has no session panel. */
  canShowPanel: boolean;
  activeSession?: BuildSession;
  activeProject?: BuildRepo;
  onOpenSessions: () => void;
  onShowPanel: () => void;
}) {
  return (
    <header className="flex min-h-13 shrink-0 flex-wrap items-center gap-x-3 gap-y-2 px-4 py-2">
      {compact ? (
        <Button
          type="button"
          variant="ghost"
          size="icon"
          aria-label="Show threads"
          onClick={onOpenSessions}
        >
          <QuietIcon name="list" />
        </Button>
      ) : null}
      <div className="flex min-w-0 flex-1 basis-40 flex-col">
        <div className="flex min-w-0 items-center gap-2">
          <h1 className="min-w-0 truncate text-base font-medium">
            {activeSession ? activeSession.title : "Build Workspace"}
          </h1>
          {activeSession ? (
            <Badge variant={statusBadgeVariant(activeSession.status)}>
              {statusLabel(activeSession.status)}
            </Badge>
          ) : null}
        </div>
        <p className="flex min-w-0 items-center gap-1 font-mono text-xs text-subtle-foreground">
          {activeProject ? (
            <>
              <FolderGit2
                className="size-3 shrink-0 text-icon"
                aria-hidden="true"
              />
              <span className="max-w-1/3 shrink-0 truncate font-sans">
                {activeProject.name}
              </span>
              {activeSession ? <span aria-hidden="true">·</span> : null}
            </>
          ) : null}
          {activeSession?.branchName ? (
            <>
              <GitBranch
                className="size-3 shrink-0 text-icon"
                aria-hidden="true"
              />
              <span
                className="max-w-1/3 shrink-0 truncate"
                title={activeSession.branchName}
              >
                {activeSession.branchName}
              </span>
              <span aria-hidden="true">·</span>
            </>
          ) : null}
          {activeSession ? (
            <span className="min-w-0 truncate" title={activeSession.repoPath}>
              {activeSession.repoPath}
            </span>
          ) : null}
        </p>
      </div>
      {canShowPanel && (compact || !panelOpen) ? (
        <Button
          type="button"
          variant="ghost"
          size="icon"
          aria-label="Show session panel"
          title="Show session panel"
          onClick={onShowPanel}
        >
          <QuietIcon name="panelR" />
        </Button>
      ) : null}
    </header>
  );
}
