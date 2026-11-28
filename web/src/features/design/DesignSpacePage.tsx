import { useEffect, useMemo, useState, type ReactNode } from "react";
import {
  useMutation,
  useQueries,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { Palette } from "lucide-react";
import { Link, useNavigate, useParams } from "react-router-dom";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { agentKeys, agentsApi } from "@/features/agents/api";
import type { InputRequest } from "@/features/chat/api";
import { watchConversationChanges } from "@/features/chat/conversationEvents";
import { spaceKeys, spacesApi } from "@/features/spaces/api";
import { designApi, designKeys, MAX_FRAME_BYTES, type DesignFile } from "./api";
import { DesignCanvas, type CanvasFrame } from "./DesignCanvas";
import { DesignChatPanel } from "./DesignChatPanel";
import { DesignFilePanel, RegisterFileForm } from "./DesignFilePanel";
import { DesignInspector, type InspectorTarget } from "./DesignInspector";
import {
  findLayer,
  layoutFrames,
  parseFrame,
  type FrameSize,
  type ParsedFrame,
} from "./frameModel";

const SPACE_ID = "design";

export function DesignSpacePage() {
  const { fileId } = useParams<{ fileId?: string }>();
  const navigate = useNavigate();
  const client = useQueryClient();
  const spacesQuery = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
  });
  const space = spacesQuery.data?.find((item) => item.id === SPACE_ID);
  const ready = Boolean(space?.installed && space.enabled);

  const refreshSpaces = () =>
    Promise.all([
      client.invalidateQueries({ queryKey: spaceKeys.all }),
      client.invalidateQueries({ queryKey: spaceKeys.catalog }),
      client.invalidateQueries({ queryKey: designKeys.all }),
    ]);
  const installMutation = useMutation({
    mutationFn: () => spacesApi.install("builtin:design"),
    onSuccess: refreshSpaces,
  });
  const enableMutation = useMutation({
    mutationFn: () => spacesApi.toggle(SPACE_ID, true),
    onSuccess: refreshSpaces,
  });

  return (
    <section
      className="flex h-full min-h-0 flex-1 flex-col"
      aria-label="Design Space"
    >
      <AsyncContent
        pending={spacesQuery.isPending}
        error={spacesQuery.error}
        retry={() => spacesQuery.refetch()}
        pendingTitle="Loading Design Space..."
        errorTitle="Unable to load Spaces"
      >
        {!space?.installed ? (
          <Gate
            error={installMutation.error}
            title="Design Space is not installed"
            description="Install the built-in Design Space to keep design files as folders of frames that your bots draw."
            action="Install Design"
            pending={installMutation.isPending}
            onAction={() => installMutation.mutate()}
          />
        ) : !ready ? (
          <Gate
            error={enableMutation.error}
            title="Design Space is turned off"
            description="Turn on Design Space to open design files and ask Main to draw frames."
            action="Enable Design Space"
            pending={enableMutation.isPending}
            onAction={() => enableMutation.mutate()}
          />
        ) : (
          <DesignWorkspace
            fileId={fileId}
            onSelectFile={(id) => navigate(`/spaces/design/${id}`)}
          />
        )}
      </AsyncContent>
    </section>
  );
}

function Gate({
  error,
  title,
  description,
  action,
  pending,
  onAction,
}: {
  error: unknown;
  title: string;
  description: string;
  action: string;
  pending: boolean;
  onAction: () => void;
}) {
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 p-6">
      <ErrorNotice error={error} />
      <EmptyState title={title} description={description}>
        <div className="flex flex-wrap items-center justify-center gap-2">
          <Button onClick={onAction} disabled={pending}>
            <Palette />
            {action}
          </Button>
          <Button
            variant="secondary"
            nativeButton={false}
            render={<Link to="/spaces" />}
          >
            Open Spaces
          </Button>
        </div>
      </EmptyState>
    </div>
  );
}

function DesignWorkspace({
  fileId,
  onSelectFile,
}: {
  fileId?: string;
  onSelectFile: (id: string) => void;
}) {
  const client = useQueryClient();
  const filesQuery = useQuery({
    queryKey: designKeys.files(),
    queryFn: () => designApi.listFiles(),
  });
  const registerMutation = useMutation({
    mutationFn: designApi.registerFile,
    onSuccess: async (file: DesignFile) => {
      await client.invalidateQueries({ queryKey: designKeys.files() });
      onSelectFile(file.id);
    },
  });
  const files = filesQuery.data?.items ?? [];
  const activeId = fileId ?? files[0]?.id;

  return (
    <AsyncContent
      pending={filesQuery.isPending}
      error={filesQuery.error}
      retry={() => filesQuery.refetch()}
      pendingTitle="Loading design files..."
      errorTitle="Unable to load design files"
    >
      {activeId ? (
        <DesignFileView
          key={activeId}
          fileId={activeId}
          files={files}
          onSelectFile={onSelectFile}
          onRegister={(input) => registerMutation.mutate(input)}
          registering={registerMutation.isPending}
          registerError={registerMutation.error}
        />
      ) : (
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 p-6">
          <ErrorNotice error={registerMutation.error} />
          <EmptyState
            title="No design files yet"
            description="A design file is a folder on this Mac. Its subfolders are pages and its .svg and .html files are frames. Main's turns on it can write only there."
          >
            <div className="w-80">
              <RegisterFileForm
                onSubmit={(input) => registerMutation.mutate(input)}
                pending={registerMutation.isPending}
              />
            </div>
          </EmptyState>
        </div>
      )}
    </AsyncContent>
  );
}

function DesignFileView({
  fileId,
  files,
  onSelectFile,
  onRegister,
  registering,
  registerError,
}: {
  fileId: string;
  files: DesignFile[];
  onSelectFile: (id: string) => void;
  onRegister: (input: { path: string; name?: string }) => void;
  registering: boolean;
  registerError: unknown;
}) {
  const client = useQueryClient();
  const [selectedPage, setSelectedPage] = useState<string | null>(null);
  const [selectedFrame, setSelectedFrame] = useState<string | null>(null);
  const [selectedLayer, setSelectedLayer] = useState<string | null>(null);
  const [zoom, setZoom] = useState(0.4);
  const [draft, setDraft] = useState("");

  const detailQuery = useQuery({
    queryKey: designKeys.file(fileId),
    queryFn: () => designApi.getFile(fileId),
    // Bots write frames as files; look again while the screen is open.
    refetchInterval: 5000,
  });
  const detail = detailQuery.data;
  const pages = useMemo(() => detail?.pages ?? [], [detail?.pages]);
  const page =
    pages.find((item) => item.folder === selectedPage) ?? pages[0] ?? null;
  const pageFrames = useMemo(() => page?.frames ?? [], [page]);

  const frameResults = useQueries({
    queries: pageFrames.map((frame) => ({
      queryKey: designKeys.frame(
        fileId,
        frame.path,
        frame.modifiedAt,
        frame.bytes,
      ),
      queryFn: () => designApi.getFrame(fileId, frame.path),
      enabled: frame.bytes <= MAX_FRAME_BYTES,
      staleTime: Infinity,
    })),
    combine: (results) =>
      results.map((result) => ({
        content: result.data?.content,
        failed: Boolean(result.error),
      })),
  });

  const parsed = useMemo(() => {
    const map = new Map<string, ParsedFrame>();
    pageFrames.forEach((frame, index) => {
      const content = frameResults[index]?.content;
      if (content !== undefined) {
        map.set(frame.path, parseFrame(content, frame.kind));
      }
    });
    return map;
  }, [pageFrames, frameResults]);

  const sizes = useMemo(() => {
    const map = new Map<string, FrameSize>();
    for (const [path, frame] of parsed) map.set(path, frame.size);
    return map;
  }, [parsed]);

  const canvasFrames: CanvasFrame[] = layoutFrames(pageFrames, sizes).map(
    (placed, index) => {
      const result = frameResults[index];
      return {
        ...placed,
        content: result?.content,
        notice:
          placed.frame.bytes > MAX_FRAME_BYTES
            ? "Over 2 MB, not drawn"
            : result?.failed
              ? "This frame cannot be read"
              : undefined,
      };
    },
  );

  const selectedPlaced = canvasFrames.find(
    (item) => item.frame.path === selectedFrame,
  );
  const selectedLayerNode =
    selectedFrame && selectedLayer
      ? findLayer(parsed.get(selectedFrame)?.layers ?? [], selectedLayer)
      : undefined;
  const target: InspectorTarget | null = selectedLayerNode
    ? { label: selectedLayerNode.name, props: selectedLayerNode.props }
    : selectedPlaced
      ? {
          label: selectedPlaced.frame.name,
          props: {
            x: selectedPlaced.x,
            y: selectedPlaced.y,
            ...selectedPlaced.size,
          },
        }
      : null;

  // Chat with Main on this file's conversation.
  const conversationId = detail?.file.conversationId;
  const conversationQuery = useQuery({
    queryKey: designKeys.conversation(conversationId ?? ""),
    queryFn: () => designApi.listConversationUpdates(conversationId ?? ""),
    enabled: Boolean(conversationId),
  });
  useEffect(() => {
    if (!conversationId) return;
    const controller = new AbortController();
    watchConversationChanges(
      controller.signal,
      () => {
        void client.invalidateQueries({
          queryKey: designKeys.conversation(conversationId),
        });
        void client.invalidateQueries({ queryKey: designKeys.file(fileId) });
      },
      () => undefined,
      conversationId,
    );
    return () => controller.abort();
  }, [client, conversationId, fileId]);
  const updates = conversationQuery.data;
  const messages = useMemo(() => {
    if (!updates) return [];
    const items =
      updates.kind === "snapshot" ? updates.messages : updates.upserts;
    return items.map((item) => item.message);
  }, [updates]);
  const pendingRequests: InputRequest[] =
    updates?.state?.pendingInputRequests ?? [];
  const activeRun = updates?.state?.activeRun ?? null;
  const working = Boolean(
    activeRun &&
    !["completed", "failed", "cancelled"].includes(
      activeRun.state.toLowerCase(),
    ),
  );

  const mainQuery = useQuery({
    queryKey: agentKeys.main,
    queryFn: ({ signal }) => agentsApi.getMain(signal),
  });
  const main = mainQuery.data;
  const botName = main?.name || "Dino";

  const sendMutation = useMutation({
    mutationFn: (message: string) =>
      designApi.sendMessage(fileId, {
        message,
        page: page?.name,
        frame: selectedPlaced?.frame.path,
        steering: working && activeRun ? { runId: activeRun.id } : undefined,
      }),
    onSuccess: async () => {
      setDraft("");
      if (conversationId) {
        await client.invalidateQueries({
          queryKey: designKeys.conversation(conversationId),
        });
      }
    },
  });

  const send = () => {
    const text = draft.trim();
    if (!text || sendMutation.isPending) return;
    sendMutation.mutate(text);
  };

  if (detailQuery.isPending || detailQuery.error || !detail) {
    return (
      <AsyncContent
        pending={detailQuery.isPending}
        error={detailQuery.error}
        retry={() => detailQuery.refetch()}
        pendingTitle="Opening design file..."
        errorTitle="Unable to open this design file"
      >
        {null}
      </AsyncContent>
    );
  }

  const avatar: ReactNode = main ? (
    <AgentAvatar id={main.id} name={main.name} avatar={main.avatar} size={22} />
  ) : null;

  return (
    <div className="flex min-h-0 flex-1">
      <h1 className="sr-only">
        Design · {detail.file.name}
        {page ? ` · ${page.name}` : ""}
      </h1>
      <DesignFilePanel
        files={files}
        file={detail.file}
        pages={pages}
        selectedPage={page?.folder ?? null}
        onSelectPage={(name) => {
          setSelectedPage(name);
          setSelectedFrame(null);
          setSelectedLayer(null);
        }}
        frames={pageFrames.map((frame) => ({
          path: frame.path,
          name: frame.name,
          layers: parsed.get(frame.path)?.layers ?? [],
        }))}
        selectedFrame={selectedFrame}
        selectedLayer={selectedLayer}
        onSelectFrame={(path) => {
          setSelectedFrame(path);
          setSelectedLayer(null);
        }}
        onSelectLayer={(path, layerId) => {
          setSelectedFrame(path);
          setSelectedLayer(layerId);
        }}
        onSelectFile={onSelectFile}
        onRegister={onRegister}
        registering={registering}
        registerError={registerError}
      />
      <DesignCanvas
        frames={canvasFrames}
        zoom={zoom}
        selectedFrame={selectedFrame}
        selectedLayerBox={selectedLayerNode?.props}
        onSelectFrame={(path) => {
          setSelectedFrame(path);
          setSelectedLayer(null);
        }}
        emptyState={
          <EmptyState
            title={detail.folderError ? "Folder unavailable" : "No frames yet"}
            description={
              detail.folderError ??
              `Ask ${botName} to draw a frame. Frames are .svg and .html files in ${detail.file.path}.`
            }
          />
        }
      />
      <aside
        aria-label={`Properties and ${botName}`}
        className="flex min-h-0 w-[292px] shrink-0 flex-col border-l border-hair bg-background"
      >
        <DesignInspector
          people={
            avatar ? (
              <span title={botName} className="inline-flex">
                {avatar}
              </span>
            ) : null
          }
          zoom={zoom}
          onZoom={setZoom}
          target={target}
        />
        <DesignChatPanel
          botName={botName}
          avatar={avatar}
          messages={messages}
          pendingRequests={pendingRequests}
          conversationKey={designKeys.conversation(conversationId ?? "")}
          working={working}
          value={draft}
          onValueChange={setDraft}
          onSend={send}
          sending={sendMutation.isPending}
          error={sendMutation.error}
        />
      </aside>
    </div>
  );
}
