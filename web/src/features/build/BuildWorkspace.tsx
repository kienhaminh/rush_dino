import type { CSSProperties } from "react";
import { cn } from "cn";
import { EmptyState, ErrorNotice } from "@/components/AsyncContent";
import { MarkdownLinkProvider } from "@/components/conversation/MarkdownContent";
import { BuildMissionFeed } from "@/components/spaces/BuildMissionFeed";
import { Composer } from "@/components/ui/composer";
import {
  MessageScroller,
  MessageScrollerButton,
  MessageScrollerContent,
  MessageScrollerItem,
  MessageScrollerProvider,
  MessageScrollerViewport,
} from "@/components/ui/message-scroller";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { officeLinkPageId } from "@/features/office/officeModel";
import { useIsMobile } from "@/hooks/use-mobile";
import { buildKeys } from "./api";
import { SheetHeading } from "./BuildGate";
import { BuildInspector } from "./BuildInspector";
import { BuildWorkspaceHeader } from "./BuildWorkspaceHeader";
import { NewProjectDialog } from "./project/NewProjectDialog";
import { NewSessionStart, ProjectChip } from "./project/NewSessionStart";
import { ProjectReviewNotice } from "./project/ProjectReviewNotice";
import { ProjectSettingsPanel } from "./project/ProjectSettingsPanel";
import { ProjectSidebar } from "./project/ProjectSidebar";
import { SessionPanel } from "./session/SessionPanel";
import { SessionResultProof } from "./session/SessionResultProof";
import { openPage } from "./session/useSessionPanelState";
import { useBuildWorkspace } from "./useBuildWorkspace";

export function BuildWorkspace({
  sessionId,
  onSelectSession,
  onClearSession,
}: {
  sessionId?: string;
  onSelectSession: (id: string) => void;
  onClearSession: () => void;
}) {
  // Below 1024 px the sessions and the inspector open as sheets.
  const compact = useIsMobile(1024);
  const ws = useBuildWorkspace({
    sessionId,
    compact,
    onSelectSession,
    onClearSession,
  });

  const openProjectForm = () => ws.setProjectFormOpen(true);
  // The session panel belongs to an open session; the new session screen has none.
  const panelShown = Boolean(ws.activeSession) && ws.sidePanel.open;

  const sessionList = (
    <ProjectSidebar
      repos={ws.repos}
      sessions={ws.allSessions}
      openProjectId={ws.activeProject?.id}
      activeSessionId={ws.activeSession?.id}
      onSelectSession={(id) => {
        ws.setSessionsOpen(false);
        onSelectSession(id);
      }}
      onNewThread={ws.handleNewThread}
      onPin={(target, pinned) => ws.pinMutation.mutate({ target, pinned })}
    />
  );

  const inspector = (
    <BuildInspector
      onOpenDiff={(path) => {
        ws.updatePanel({ tab: "changes", diffPath: path });
        ws.showPanel();
      }}
      session={ws.activeSession}
      tasks={ws.sessionDetailQuery.data?.tasks ?? []}
      teamMessages={ws.sessionDetailQuery.data?.teamMessages ?? []}
      agentsById={ws.agentsById}
    >
      <ProjectSettingsPanel
        project={ws.activeProject}
        hasStarterRoles={ws.hasStarterRoles}
        onSaveProject={(repoId, input) =>
          ws.updateRepoMutation.mutateAsync({ repoId, input })
        }
        savingProject={ws.updateRepoMutation.isPending}
        onBootstrapTeam={() => ws.bootstrapTeamMutation.mutate()}
        bootstrappingTeam={ws.bootstrapTeamMutation.isPending}
      />
    </BuildInspector>
  );

  const panel = (desktop: boolean) => (
    <SessionPanel
      sessionId={ws.activeSession?.id}
      overview={inspector}
      state={ws.panelState}
      update={ws.updatePanel}
      onClose={
        desktop
          ? () => ws.sidePanel.setOpen(false)
          : () => ws.setInspectorOpen(false)
      }
      onResizeStart={desktop ? ws.sidePanel.onResizeStart : undefined}
    />
  );

  return (
    <div
      className={cn(
        "grid h-full min-h-0 grid-cols-1",
        panelShown
          ? "lg:grid-cols-[17rem_minmax(0,1fr)_min(var(--side-panel-width),max(320px,calc(100%-41rem)))]"
          : "lg:grid-cols-[17rem_minmax(0,1fr)]",
      )}
      style={
        { "--side-panel-width": `${ws.sidePanel.width}px` } as CSSProperties
      }
    >
      {compact ? (
        <>
          <Sheet open={ws.sessionsOpen} onOpenChange={ws.setSessionsOpen}>
            <SheetContent side="left" showCloseButton={false} size="sm">
              <SheetHeading
                title="Threads"
                onClose={() => ws.setSessionsOpen(false)}
              />
              <nav
                aria-label="Threads"
                className="flex min-h-0 flex-1 flex-col"
              >
                {sessionList}
              </nav>
            </SheetContent>
          </Sheet>
          <Sheet
            open={Boolean(ws.activeSession) && ws.inspectorOpen}
            onOpenChange={ws.setInspectorOpen}
          >
            <SheetContent side="right" showCloseButton={false} size="sm">
              <SheetTitle className="sr-only">Session panel</SheetTitle>
              <aside
                aria-label="Session panel"
                className="flex min-h-0 flex-1 flex-col"
              >
                {panel(false)}
              </aside>
            </SheetContent>
          </Sheet>
        </>
      ) : (
        <nav
          aria-label="Threads"
          className="flex min-h-0 flex-col border-r border-hair"
        >
          {sessionList}
        </nav>
      )}

      <section aria-label="Build thread" className="flex min-h-0 flex-col">
        <BuildWorkspaceHeader
          compact={compact}
          panelOpen={ws.sidePanel.open}
          canShowPanel={Boolean(ws.activeSession)}
          activeSession={ws.activeSession}
          activeProject={ws.activeProject}
          onOpenSessions={() => ws.setSessionsOpen(true)}
          onShowPanel={ws.showPanel}
        />

        <MessageScrollerProvider
          key={ws.activeSession?.id ?? "empty"}
          autoScroll
          defaultScrollPosition="end"
        >
          <MessageScroller className="min-h-0 flex-1">
            <MessageScrollerViewport aria-label="Build conversation">
              <MessageScrollerContent
                className="mx-auto mt-2 w-full max-w-3xl"
                layout="transcript"
              >
                {ws.combinedError ? (
                  <MessageScrollerItem messageId="error-notice">
                    <ErrorNotice error={ws.combinedError} />
                  </MessageScrollerItem>
                ) : null}
                {ws.reviewPending ? (
                  <MessageScrollerItem messageId="project-review">
                    <ProjectReviewNotice
                      projectName={ws.reviewProject?.name ?? "this project"}
                      confirming={
                        ws.reviewMutation.isPending ||
                        ws.createSessionMutation.isPending
                      }
                      onConfirm={() =>
                        ws.reviewMutation.mutate(ws.reviewPending!)
                      }
                    />
                  </MessageScrollerItem>
                ) : null}
                {!ws.activeSession ? (
                  <MessageScrollerItem messageId="new-session">
                    <NewSessionStart
                      repos={ws.repos}
                      selectedId={ws.activeProject?.id}
                      onPick={ws.handlePickProject}
                      onChooseFolder={openProjectForm}
                    />
                  </MessageScrollerItem>
                ) : ws.timeline.length === 0 &&
                  ws.pendingRequests.length === 0 &&
                  !ws.isRunActive ? (
                  <MessageScrollerItem messageId="empty-ready">
                    <EmptyState
                      title="Session ready"
                      description="Send an engineering goal below to kick off analysis and autonomous team execution."
                    />
                  </MessageScrollerItem>
                ) : (
                  <MarkdownLinkProvider
                    value={(href) => {
                      const pageId = officeLinkPageId(href);
                      if (!pageId) return false;
                      ws.updatePanel((state) => openPage(state, pageId));
                      ws.showPanel();
                      return true;
                    }}
                  >
                    <BuildMissionFeed
                      timeline={ws.timeline}
                      agentsById={ws.agentsById}
                      tasks={ws.sessionDetailQuery.data?.tasks ?? []}
                      sessionId={ws.activeSession.id}
                      ResultProof={SessionResultProof}
                      pendingRequests={ws.pendingRequests}
                      conversationKey={buildKeys.conversation(
                        ws.activeConversationId ?? "",
                      )}
                      working={ws.isRunActive}
                      sessionTitle={ws.activeSession.title}
                    />
                  </MarkdownLinkProvider>
                )}
              </MessageScrollerContent>
            </MessageScrollerViewport>
            <MessageScrollerButton aria-label="Scroll to latest" />
          </MessageScroller>
        </MessageScrollerProvider>

        <div className="shrink-0 px-4 pt-1 pb-4">
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-1.5">
            <Composer
              label="Build prompt"
              placeholder={
                ws.isRunActive
                  ? "Steer the active build run…"
                  : ws.activeSession
                    ? "Describe what to build, fix, or refactor…"
                    : "Describe a task or ask a question"
              }
              value={ws.composerText}
              onValueChange={ws.setComposerText}
              onSubmit={ws.handleSend}
              submitOnEnter={false}
              textareaProps={{ onKeyDown: ws.handleComposerKeyDown }}
              sendLabel={ws.isRunActive ? "Steer" : "Send"}
              sending={ws.sending}
              canSubmit={
                Boolean(ws.activeSession || ws.activeProject) &&
                Boolean(ws.composerText.trim())
              }
              rows={2}
              tools={
                ws.isRunActive ? (
                  <span className="px-1 text-xs text-subtle-foreground">
                    Steers the team at the next safe step
                  </span>
                ) : !ws.activeSession ? (
                  <ProjectChip
                    repos={ws.repos}
                    selected={ws.activeProject}
                    onPick={ws.handlePickProject}
                    onChooseFolder={openProjectForm}
                  />
                ) : null
              }
            />
          </div>
        </div>
      </section>

      {compact || !panelShown ? null : (
        <aside
          aria-label="Session panel"
          className="flex min-h-0 flex-col border-l border-hair"
        >
          {panel(true)}
        </aside>
      )}

      {ws.projectFormOpen ? (
        <NewProjectDialog
          creating={ws.addRepoMutation.isPending}
          onClose={() => ws.setProjectFormOpen(false)}
          onCreate={(input) => ws.addRepoMutation.mutateAsync(input)}
        />
      ) : null}
    </div>
  );
}
