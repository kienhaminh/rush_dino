import {
  useEffect,
  useMemo,
  useState,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from "react";
import { useQuery } from "@tanstack/react-query";
import { ChevronDown, FolderTree, X } from "lucide-react";
import { cn } from "cn";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { OfficePagePanel } from "@/features/office/OfficePagePanel";
import { officeApi, officeKeys } from "@/features/office/api";
import { ApiError } from "@/lib/http";
import { buildApi, buildKeys } from "../api";
import {
  DiffViewer,
  DocsListView,
  FileTreeView,
  FileViewer,
  Note,
} from "../files/BuildFileViews";
import { ProcessesTab } from "../BuildProcesses";
import { errorText, isMarkdown } from "../files/buildFiles";
import { useSessionProcesses } from "./useSessionProcesses";
import {
  closePage,
  tabPageId,
  type FixedTab,
  type PanelTab,
  type PanelUpdate,
  type SessionPanelState,
} from "./useSessionPanelState";

const FIXED_LABELS: Record<FixedTab, string> = {
  overview: "Overview",
  changes: "Changes",
  files: "Files",
  processes: "Processes",
};

/**
 * The session panel beside the thread: Overview, Changes, Files and Processes, then one tab per
 * Office page opened from the feed (docs/features/spaces.md, Workspace tabs).
 */
export function SessionPanel({
  sessionId,
  overview,
  state,
  update,
  onClose,
  onResizeStart,
}: {
  sessionId?: string;
  /** The Session Inspector. */
  overview: ReactNode;
  state: SessionPanelState;
  update: (change: PanelUpdate) => void;
  /** Hides the panel. */
  onClose: () => void;
  /** Starts dragging the panel's left edge; absent where it cannot be resized. */
  onResizeStart?: (event: ReactPointerEvent<HTMLDivElement>) => void;
}) {
  const gitQuery = useQuery({
    queryKey: buildKeys.sessionGit(sessionId ?? ""),
    queryFn: () => buildApi.getSessionGit(sessionId ?? ""),
    enabled: Boolean(sessionId),
  });
  const changes = gitQuery.data?.changes;
  const changeCount = changes?.state === "ready" ? changes.totalFiles : null;
  const processes = useSessionProcesses(
    sessionId ?? "",
    state.tab === "processes",
  );
  const running = (processes.data?.items ?? []).filter(
    (item) => item.state === "running",
  ).length;

  const counts: Partial<Record<FixedTab, ReactNode>> = {
    changes:
      changeCount !== null ? (
        <span className="text-xs text-subtle-foreground tabular-nums">
          {changeCount}
        </span>
      ) : null,
    processes:
      running > 0 ? (
        <span
          className="rounded-full bg-accent px-1.5 text-xs text-accent-foreground tabular-nums"
          aria-label={`${running} running`}
        >
          {running}
        </span>
      ) : null,
  };

  const pageId = tabPageId(state.tab);
  let body: ReactNode;
  if (state.tab === "overview") {
    body = <ScrollArea className="min-h-0 flex-1">{overview}</ScrollArea>;
  } else if (!sessionId) {
    body = <Note>Select a session to see its project.</Note>;
  } else if (state.tab === "changes") {
    body = <ChangesTab sessionId={sessionId} state={state} update={update} />;
  } else if (state.tab === "files") {
    body = <FilesTab sessionId={sessionId} state={state} update={update} />;
  } else if (state.tab === "processes") {
    body = (
      <ProcessesTab
        sessionId={sessionId}
        processId={state.processId}
        onOpen={(processId) => update({ processId })}
      />
    );
  } else if (pageId) {
    body = (
      <OfficePagePanel
        key={pageId}
        pageId={pageId}
        onClose={() => update((s) => closePage(s, pageId))}
      />
    );
  }

  return (
    <div className="relative flex h-full min-h-0 flex-col">
      {onResizeStart ? (
        <div
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize the session panel"
          onPointerDown={onResizeStart}
          className="absolute inset-y-0 -left-1 z-10 w-2 cursor-col-resize touch-none hover:bg-hair"
        />
      ) : null}
      <div className="flex h-11 shrink-0 items-center gap-1 border-b border-hair pr-1.5 pl-2">
        <Tabs
          value={state.tab}
          onValueChange={(value) => update({ tab: value as PanelTab })}
          className="min-w-0 flex-1"
        >
          <TabsList
            aria-label="Session panel"
            className="max-w-full justify-start overflow-x-auto [scrollbar-width:none]"
          >
            {(Object.keys(FIXED_LABELS) as FixedTab[]).map((tab) => (
              <TabsTrigger key={tab} value={tab} className="flex-none">
                {FIXED_LABELS[tab]}
                {counts[tab]}
              </TabsTrigger>
            ))}
            {state.pages.length > 0 ? (
              <span
                aria-hidden="true"
                className="mx-1 h-4 w-px shrink-0 bg-hair-strong"
              />
            ) : null}
            {state.pages.map((id) => (
              <PageTab
                key={id}
                pageId={id}
                onClose={() => update((s) => closePage(s, id))}
              />
            ))}
          </TabsList>
        </Tabs>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label="Hide session panel"
          title="Hide session panel"
          onClick={onClose}
        >
          <QuietIcon name="panelR" />
        </Button>
      </div>
      <div className="flex min-h-0 flex-1 flex-col">{body}</div>
    </div>
  );
}

/** An Office page's tab: its title, and a close button beside it. A page that is gone closes. */
function PageTab({ pageId, onClose }: { pageId: string; onClose: () => void }) {
  const query = useQuery({
    queryKey: officeKeys.page(pageId),
    queryFn: () => officeApi.getPage(pageId),
    retry: false,
  });
  const missing = query.error instanceof ApiError && query.error.status === 404;
  useEffect(() => {
    if (missing) onClose();
  }, [missing, onClose]);
  const title = query.data?.title?.trim() || "Untitled page";
  return (
    <span className="flex shrink-0 items-center">
      <TabsTrigger
        value={`page:${pageId}`}
        className="flex-none"
        onAuxClick={(event) => {
          if (event.button === 1) onClose();
        }}
      >
        <span className="max-w-40 truncate">{title}</span>
      </TabsTrigger>
      <Button
        type="button"
        variant="ghost"
        size="icon-xs"
        aria-label={`Close ${title}`}
        onClick={onClose}
      >
        <X />
      </Button>
    </span>
  );
}

/** The changed files above the opened file's diff. */
function ChangesTab({
  sessionId,
  state,
  update,
}: {
  sessionId: string;
  state: SessionPanelState;
  update: (change: PanelUpdate) => void;
}) {
  const query = useQuery({
    queryKey: buildKeys.sessionGit(sessionId),
    queryFn: () => buildApi.getSessionGit(sessionId),
  });
  if (query.isPending) return <Note>Reading the branch…</Note>;
  if (query.isError) return <Note>{errorText(query.error)}</Note>;
  const changes = query.data.changes;
  if (changes.state !== "ready")
    return <Note>This session has no branch changes to show.</Note>;
  if (changes.files.length === 0)
    return <Note>The branch changes no files yet.</Note>;
  const opened =
    changes.files.find((file) => file.path === state.diffPath)?.path ??
    changes.files[0]?.path ??
    "";
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <ul
        aria-label="Changed files"
        className="flex max-h-48 shrink-0 flex-col overflow-y-auto border-b border-hair px-2 py-1.5"
      >
        {changes.files.map((file) => (
          <li key={file.path}>
            <button
              type="button"
              aria-current={file.path === opened ? "true" : undefined}
              onClick={() => update({ diffPath: file.path })}
              className={cn(
                "flex h-7 w-full items-center gap-2 rounded-md px-2 text-left hover:bg-item",
                file.path === opened && "bg-sidebar-accent",
              )}
            >
              <span className="min-w-0 flex-1 truncate font-mono text-xs text-foreground">
                {file.path}
              </span>
              {file.added !== null && file.added !== undefined ? (
                <span className="font-mono text-xs text-success">
                  +{file.added}
                </span>
              ) : null}
              {file.deleted ? (
                <span className="font-mono text-xs text-destructive">
                  −{file.deleted}
                </span>
              ) : null}
            </button>
          </li>
        ))}
      </ul>
      <ScrollArea className="min-h-0 flex-1">
        <div className="px-3 pt-2 pb-4">
          <DiffViewer sessionId={sessionId} path={opened} />
        </div>
      </ScrollArea>
    </div>
  );
}

/** The file tree behind a picker that names the opened file, and that file below it. */
function FilesTab({
  sessionId,
  state,
  update,
}: {
  sessionId: string;
  state: SessionPanelState;
  update: (change: PanelUpdate) => void;
}) {
  const [picking, setPicking] = useState(!state.filePath);
  const treeQuery = useQuery({
    queryKey: buildKeys.tree(sessionId),
    queryFn: () => buildApi.getTree(sessionId),
  });
  const filePath = state.filePath;
  const inTree = useMemo(
    () =>
      !filePath || !treeQuery.data || treeQuery.data.files.includes(filePath),
    [filePath, treeQuery.data],
  );
  const open = (path: string) => {
    update({ filePath: path });
    setPicking(false);
  };
  const markdown = filePath ? isMarkdown(filePath) : false;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b border-hair px-2 py-1.5">
        <button
          type="button"
          aria-expanded={picking}
          aria-label="Pick a file"
          onClick={() => setPicking((value) => !value)}
          className="flex h-7 min-w-0 flex-1 items-center gap-1.5 rounded-md bg-item px-2 text-left hover:bg-sidebar-accent"
        >
          <FolderTree
            className="size-3.5 shrink-0 text-icon"
            aria-hidden="true"
          />
          <span className="min-w-0 flex-1 truncate font-mono text-xs text-foreground">
            {filePath ?? "Choose a file"}
          </span>
          <ChevronDown
            className={cn(
              "size-3.5 shrink-0 text-icon",
              picking && "rotate-180",
            )}
            aria-hidden="true"
          />
        </button>
        <ToggleGroup
          aria-label="Files shown"
          variant="segmented"
          size="sm"
          spacing={1}
          value={[state.filesMode]}
          onValueChange={(values) => {
            if (values[0]) {
              update({ filesMode: values[0] as "all" | "docs" });
              setPicking(true);
            }
          }}
        >
          <ToggleGroupItem value="all">All</ToggleGroupItem>
          <ToggleGroupItem value="docs">Docs</ToggleGroupItem>
        </ToggleGroup>
        {markdown && !picking ? (
          <ToggleGroup
            aria-label="Markdown view"
            variant="segmented"
            size="sm"
            spacing={1}
            value={[state.markdownSource ? "source" : "rendered"]}
            onValueChange={(values) => {
              if (values[0]) update({ markdownSource: values[0] === "source" });
            }}
          >
            <ToggleGroupItem value="rendered">Rendered</ToggleGroupItem>
            <ToggleGroupItem value="source">Source</ToggleGroupItem>
          </ToggleGroup>
        ) : null}
      </div>
      <ScrollArea className="min-h-0 flex-1">
        <div className="px-3 pt-2 pb-4">
          {picking ? (
            treeQuery.isPending ? (
              <Note>Reading the project…</Note>
            ) : treeQuery.isError ? (
              <Note>{errorText(treeQuery.error)}</Note>
            ) : state.filesMode === "docs" ? (
              <DocsListView tree={treeQuery.data} onOpen={open} />
            ) : (
              <FileTreeView tree={treeQuery.data} onOpen={open} />
            )
          ) : filePath && !inTree ? (
            <Note>{filePath} is not in the project anymore.</Note>
          ) : filePath ? (
            <FileViewer
              sessionId={sessionId}
              path={filePath}
              rendered={!state.markdownSource}
            />
          ) : null}
        </div>
      </ScrollArea>
    </div>
  );
}
