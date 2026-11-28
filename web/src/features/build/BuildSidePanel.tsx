import {
  useState,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from "react";
import { useQuery } from "@tanstack/react-query";
import { ChevronLeft } from "lucide-react";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { buildApi, buildKeys } from "./api";
import { isMarkdown } from "./buildFiles";
import {
  DiffViewer,
  DocsListView,
  FileTreeView,
  FileViewer,
} from "./BuildFileViews";

export type SidePanelTab = "overview" | "files" | "docs";

/** What the panel shows over its tabs: one file, rendered or as source, or one file's diff. */
export type SidePanelViewer =
  | { kind: "file"; path: string; rendered: boolean }
  | { kind: "diff"; path: string };

/** The Build Space's right panel: Overview, Files and Docs tabs, and a file or diff viewer. */
export function BuildSidePanel({
  sessionId,
  overview,
  viewer,
  onViewer,
  onClose,
  onResizeStart,
}: {
  sessionId?: string;
  /** The Session Inspector. */
  overview: ReactNode;
  viewer: SidePanelViewer | null;
  onViewer: (viewer: SidePanelViewer | null) => void;
  /** Hides the panel; absent inside the narrow-screen sheet, which has its own close. */
  onClose?: () => void;
  /** Starts dragging the panel's left edge; absent where the panel cannot be resized. */
  onResizeStart?: (event: ReactPointerEvent<HTMLDivElement>) => void;
}) {
  const [tab, setTab] = useState<SidePanelTab>("overview");
  const needsTree = Boolean(sessionId) && tab !== "overview" && !viewer;
  const treeQuery = useQuery({
    queryKey: buildKeys.tree(sessionId ?? ""),
    queryFn: () => buildApi.getTree(sessionId ?? ""),
    enabled: needsTree,
  });

  let body: ReactNode;
  if (viewer && sessionId) {
    body =
      viewer.kind === "diff" ? (
        <DiffViewer sessionId={sessionId} path={viewer.path} />
      ) : (
        <FileViewer
          sessionId={sessionId}
          path={viewer.path}
          rendered={viewer.rendered}
        />
      );
  } else if (tab === "overview") {
    body = overview;
  } else if (!sessionId) {
    body = (
      <p className="px-1 py-2 text-sm text-muted-foreground">
        Select a session to browse its project.
      </p>
    );
  } else if (treeQuery.isPending) {
    body = (
      <p className="px-1 py-2 text-sm text-muted-foreground">
        Reading the project…
      </p>
    );
  } else if (treeQuery.isError) {
    body = (
      <p className="px-1 py-2 text-sm text-muted-foreground">
        {treeQuery.error instanceof Error
          ? treeQuery.error.message
          : "Could not read the project."}
      </p>
    );
  } else if (tab === "files") {
    body = (
      <FileTreeView
        tree={treeQuery.data}
        onOpen={(path) => onViewer({ kind: "file", path, rendered: false })}
      />
    );
  } else {
    body = (
      <DocsListView
        tree={treeQuery.data}
        onOpen={(path) => onViewer({ kind: "file", path, rendered: true })}
      />
    );
  }

  return (
    <div className="relative flex h-full min-h-0 flex-col">
      {onResizeStart ? (
        <div
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize the side panel"
          onPointerDown={onResizeStart}
          className="absolute inset-y-0 -left-1 z-10 w-2 cursor-col-resize touch-none hover:bg-hair"
        />
      ) : null}
      <div className="flex h-11 shrink-0 items-center gap-1 px-2">
        {viewer ? (
          <>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label="Back"
              onClick={() => onViewer(null)}
            >
              <ChevronLeft />
            </Button>
            <span
              className="min-w-0 flex-1 truncate font-mono text-xs text-foreground"
              title={viewer.path}
            >
              {viewer.path}
            </span>
            {viewer.kind === "diff" ? (
              <span className="shrink-0 text-xs text-subtle-foreground">
                Diff
              </span>
            ) : isMarkdown(viewer.path) ? (
              <Button
                type="button"
                variant="ghost"
                size="xs"
                onClick={() =>
                  onViewer({ ...viewer, rendered: !viewer.rendered })
                }
              >
                {viewer.rendered ? "Source" : "Preview"}
              </Button>
            ) : null}
          </>
        ) : (
          <Tabs
            value={tab}
            onValueChange={(value) => setTab(value as SidePanelTab)}
            className="min-w-0 flex-1"
          >
            <TabsList variant="line" aria-label="Side panel views">
              <TabsTrigger value="overview">Overview</TabsTrigger>
              <TabsTrigger value="files">Files</TabsTrigger>
              <TabsTrigger value="docs">Docs</TabsTrigger>
            </TabsList>
          </Tabs>
        )}
        {onClose ? (
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label="Close side panel"
            onClick={onClose}
          >
            <QuietIcon name="close" />
          </Button>
        ) : null}
      </div>
      <ScrollArea className="min-h-0 flex-1">
        {tab === "overview" && !viewer ? (
          body
        ) : (
          <div className="px-3 pt-1 pb-4">{body}</div>
        )}
      </ScrollArea>
    </div>
  );
}
