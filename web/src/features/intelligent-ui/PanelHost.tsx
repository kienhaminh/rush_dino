import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type RefObject,
} from "react";
import { useNavigate } from "react-router-dom";
import { AlertCircleIcon, CheckIcon, LayoutDashboardIcon } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { ScrollArea } from "@/components/ui/scroll-area";
import { ApiError } from "@/lib/http";
import { chatApi } from "../chat/api";
import {
  isPanelDocument,
  isPanelState,
  isPanelStateResponse,
  isRecord,
  sha256Hex,
  type PanelAction,
  type PanelDocument,
  type PanelEvent,
  type PanelMount,
  type PanelState,
} from "./types";

type Props = {
  panel: PanelDocument;
  conversationId?: string;
  messageId: string;
};

type WriteQueue = {
  pending: PanelState | null;
  version: number;
  runner: Promise<void> | null;
};

const eventTypes = new Set(["ready", "stateChanged", "openEntity", "fallback"]);

function exactKeys(record: Record<string, unknown>, keys: string[]): boolean {
  return (
    Object.keys(record).length === keys.length &&
    keys.every((key) => Object.hasOwn(record, key))
  );
}

function validPanelEvent(
  value: unknown,
  mount: PanelMount,
  lastEventId: number,
  ready: boolean,
): value is PanelEvent {
  if (!isRecord(value)) return false;
  try {
    if (new TextEncoder().encode(JSON.stringify(value)).byteLength > 8192)
      return false;
  } catch {
    return false;
  }
  if (
    !exactKeys(value, [
      "protocolVersion",
      "panelId",
      "generationId",
      "eventId",
      "type",
      "body",
    ]) ||
    value.protocolVersion !== 1 ||
    value.panelId !== mount.panel.panelId ||
    value.generationId !== mount.generationId ||
    !Number.isSafeInteger(value.eventId) ||
    (value.eventId as number) <= lastEventId ||
    typeof value.type !== "string" ||
    !eventTypes.has(value.type) ||
    !isRecord(value.body)
  )
    return false;

  const body = value.body;

  switch (value.type) {
    case "ready":
      return !ready && exactKeys(body, []);
    case "stateChanged":
      return (
        ready &&
        exactKeys(body, ["state"]) &&
        isPanelState(body.state, mount.panel)
      );
    case "openEntity":
      return (
        ready &&
        exactKeys(body, ["actionId"]) &&
        typeof body.actionId === "string" &&
        mount.panel.actions.some((action) => action.id === body.actionId)
      );
    case "fallback":
      return (
        exactKeys(body, ["reason"]) &&
        typeof body.reason === "string" &&
        body.reason.length <= 512
      );
    default:
      return false;
  }
}

function routeForAction(action: PanelAction): string {
  const entity = encodeURIComponent(action.entityId);
  switch (action.entityType) {
    case "project":
      return `/projects/${entity}`;
    case "task":
      return `/tasks/${entity}`;
    case "workflow":
      return `/workflows/${entity}`;
  }
}

// Separate enter/leave margins keep a panel on the boundary from remounting
// on every small scroll.
const MOUNT_MARGIN = "400px 0px";
const UNMOUNT_MARGIN = "800px 0px";

/** Calls `onEnter` when the element nears its scroll viewport, `onLeave` when it is far. */
function useNearViewport(
  target: RefObject<HTMLElement | null>,
  onEnter: () => void,
  onLeave: () => void,
) {
  const callbacks = useRef({ onEnter, onLeave });
  useEffect(() => {
    callbacks.current = { onEnter, onLeave };
  }, [onEnter, onLeave]);
  useEffect(() => {
    const element = target.current;
    if (!element) return;
    const root = element.closest('[data-slot="scroll-area-viewport"]');
    const latest = (entries: IntersectionObserverEntry[]) =>
      entries[entries.length - 1]?.isIntersecting;
    let near = false;
    const enter = new IntersectionObserver(
      (entries) => {
        if (near || !latest(entries)) return;
        near = true;
        callbacks.current.onEnter();
      },
      { root, rootMargin: MOUNT_MARGIN },
    );
    const leave = new IntersectionObserver(
      (entries) => {
        if (!near || latest(entries) !== false) return;
        near = false;
        callbacks.current.onLeave();
      },
      { root, rootMargin: UNMOUNT_MARGIN },
    );
    enter.observe(element);
    leave.observe(element);
    return () => {
      enter.disconnect();
      leave.disconnect();
    };
  }, [target]);
}

function panelReadyResponse(value: unknown, panel: PanelDocument) {
  return isPanelStateResponse(value, panel);
}

export function PanelHost({
  panel,
  conversationId = "desktop",
  messageId,
}: Props) {
  const navigate = useNavigate();
  const section = useRef<HTMLElement>(null);
  const activeRef = useRef(false);
  const [mount, setMount] = useState<PanelMount | null>(null);
  const [ready, setReady] = useState(false);
  const [notice, setNotice] = useState("");
  const [failure, setFailure] = useState("");
  const [actionPending, setActionPending] = useState(false);
  const [reservedHeight, setReservedHeight] = useState<number>();
  const mounted = useRef(false);
  const sequence = useRef(0);
  const mountedGeneration = useRef<string | null>(null);
  const lastEventId = useRef(0);
  const readyRef = useRef(false);
  const failureRef = useRef("");
  const actionInFlight = useRef(false);
  const frame = useRef<HTMLIFrameElement>(null);
  const queue = useRef<WriteQueue>({
    pending: null,
    version: 0,
    runner: null,
  });
  const fallbackText =
    (typeof panel?.fallbackText === "string" && panel.fallbackText) ||
    "An interactive summary is available for this message.";
  const documentValid = isPanelDocument(panel);

  useEffect(() => {
    failureRef.current = failure;
  }, [failure]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      activeRef.current = false;
      sequence.current += 1;
      mountedGeneration.current = null;
    };
  }, []);

  // Unmounting keeps the write queue: pending saves still flush offscreen.
  const unmount = useCallback(() => {
    activeRef.current = false;
    sequence.current += 1;
    mountedGeneration.current = null;
    setMount(null);
    setReady(false);
    readyRef.current = false;
  }, []);

  const mountPanel = useCallback(
    (state: PanelState) => {
      if (!mounted.current || !activeRef.current) return;
      const nextMount: PanelMount = {
        protocolVersion: 1,
        panel,
        generationId: crypto.randomUUID(),
        state,
        dark: document.documentElement.classList.contains("dark"),
      };
      lastEventId.current = 0;
      readyRef.current = false;
      mountedGeneration.current = nextMount.generationId;
      setReady(false);
      setMount(nextMount);
      setFailure("");
    },
    [panel],
  );

  const reloadStateAfterConflict = useCallback(async () => {
    queue.current.pending = null;
    const latest = await chatApi.panelState(
      conversationId,
      messageId,
      panel.panelId,
    );
    if (!panelReadyResponse(latest, panel)) {
      if (mounted.current)
        setFailure(
          "The saved panel state could not be loaded. The text summary remains available.",
        );
      return;
    }
    queue.current.version = latest.version;
    if (mounted.current)
      setNotice(
        "This panel changed in another window. Loaded its saved state.",
      );
    if (activeRef.current) mountPanel(latest.values);
  }, [conversationId, messageId, mountPanel, panel]);

  const startWriter = useCallback((): Promise<void> => {
    if (queue.current.runner) return queue.current.runner;
    const runner = (async () => {
      while (queue.current.pending) {
        const values = queue.current.pending;
        queue.current.pending = null;
        try {
          const saved = await chatApi.savePanelState(
            conversationId,
            messageId,
            panel.panelId,
            {
              sourceHash: panel.sourceHash,
              expectedVersion: queue.current.version,
              values,
            },
          );
          if (!panelReadyResponse(saved, panel)) {
            if (mounted.current)
              setNotice("Panel changes could not be confirmed as saved.");
            queue.current.pending = null;
            break;
          }
          queue.current.version = saved.version;
        } catch (error) {
          if (error instanceof ApiError && error.status === 409) {
            try {
              await reloadStateAfterConflict();
            } catch {
              if (mounted.current)
                setFailure(
                  "The panel changed elsewhere and its saved state could not be reloaded.",
                );
            }
          } else {
            if (mounted.current)
              setNotice(
                "Panel changes could not be saved. They will not replace a newer saved version.",
              );
          }
          queue.current.pending = null;
          break;
        }
      }
    })().finally(() => {
      queue.current.runner = null;
    });
    queue.current.runner = runner;
    return runner;
  }, [conversationId, messageId, panel, reloadStateAfterConflict]);

  const enqueueState = useCallback(
    (state: PanelState) => {
      queue.current.pending = state;
      void startWriter();
    },
    [startWriter],
  );

  // Remounting always reads the saved state; the snapshot document never changes.
  const activate = useCallback(async () => {
    sequence.current += 1;
    const currentSequence = sequence.current;
    activeRef.current = true;
    mountedGeneration.current = null;
    setMount(null);
    setReady(false);
    readyRef.current = false;
    setFailure("");
    if (!documentValid) {
      setFailure("This interactive panel uses an unsupported version.");
      return;
    }
    const current = () =>
      mounted.current &&
      sequence.current === currentSequence &&
      activeRef.current;
    try {
      const actualHash = await sha256Hex(panel.source);
      if (actualHash !== panel.sourceHash) {
        if (current())
          setFailure("This interactive panel could not be verified.");
        return;
      }
      const pending = queue.current.runner;
      if (pending) await pending;
      if (!current()) return;
      const saved = await chatApi.panelState(
        conversationId,
        messageId,
        panel.panelId,
      );
      if (!current()) return;
      if (!panelReadyResponse(saved, panel)) {
        setFailure(
          "Saved panel state is unavailable or does not match this panel.",
        );
        return;
      }
      queue.current.version = saved.version;
      queue.current.pending = null;
      mountPanel(saved.values);
    } catch {
      if (current())
        setFailure(
          "The interactive view could not be loaded. The text summary remains available.",
        );
    }
  }, [conversationId, documentValid, messageId, mountPanel, panel]);

  // A failed panel keeps its fallback until the operator retries.
  const enterViewport = useCallback(() => {
    if (!failureRef.current) void activate();
  }, [activate]);
  useNearViewport(section, enterViewport, unmount);

  useEffect(() => {
    const element = section.current;
    if (!element || !ready) return;
    const observer = new ResizeObserver(() =>
      setReservedHeight(element.offsetHeight),
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, [ready]);

  const handleEntityAction = useCallback(
    async (actionId: string, generationId: string) => {
      const action = panel.actions.find(
        (candidate) => candidate.id === actionId,
      );
      const actionSequence = sequence.current;
      const isCurrentAction = () =>
        mounted.current &&
        activeRef.current &&
        sequence.current === actionSequence &&
        mountedGeneration.current === generationId;
      if (!action || !isCurrentAction() || actionInFlight.current) return;
      actionInFlight.current = true;
      setActionPending(true);
      setNotice("");
      try {
        const result = await chatApi.panelAction(
          conversationId,
          messageId,
          panel.panelId,
          { sourceHash: panel.sourceHash, actionId },
        );
        if (!isCurrentAction()) return;
        if (
          !isRecord(result) ||
          !exactKeys(result, ["kind", "entityType", "entityId"]) ||
          result.kind !== "openEntity" ||
          result.entityType !== action.entityType ||
          result.entityId !== action.entityId
        ) {
          setNotice("The requested item could not be opened.");
          return;
        }
        navigate(routeForAction(action));
      } catch {
        if (isCurrentAction())
          setNotice("The requested item could not be opened.");
      } finally {
        actionInFlight.current = false;
        if (mounted.current) setActionPending(false);
      }
    },
    [conversationId, messageId, navigate, panel],
  );

  useEffect(() => {
    if (!mount || ready || failure) return;
    const timer = window.setTimeout(() => {
      if (!readyRef.current)
        setFailure(
          "The interactive view did not finish loading. The text summary remains available.",
        );
    }, 10_000);
    return () => window.clearTimeout(timer);
  }, [failure, mount, ready]);

  useEffect(() => {
    if (!mount) return;
    const onMessage = (event: MessageEvent<unknown>) => {
      if (
        event.source !== frame.current?.contentWindow ||
        event.origin !== "null" ||
        !validPanelEvent(
          event.data,
          mount,
          lastEventId.current,
          readyRef.current,
        )
      )
        return;
      lastEventId.current = event.data.eventId;
      switch (event.data.type) {
        case "ready":
          readyRef.current = true;
          setReady(true);
          return;
        case "stateChanged":
          enqueueState(event.data.body.state as PanelState);
          return;
        case "openEntity":
          void handleEntityAction(
            event.data.body.actionId as string,
            mount.generationId,
          );
          return;
        case "fallback":
          setFailure(
            typeof event.data.body.reason === "string"
              ? event.data.body.reason
              : "The interactive view could not be rendered.",
          );
          return;
      }
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [enqueueState, handleEntityAction, mount]);

  const sendMount = () => {
    if (!mount) return;
    frame.current?.contentWindow?.postMessage(mount, "*");
  };

  const snapshotLabel = Number.isFinite(Date.parse(panel?.snapshotAt))
    ? `Snapshot ${new Date(panel.snapshotAt).toLocaleString()}`
    : "Saved snapshot";
  const status =
    notice ||
    (actionPending
      ? "Opening item…"
      : ready
        ? "Panel ready"
        : mount && !failure
          ? "Preparing interactive view…"
          : "Read-only snapshot");

  return (
    <section
      ref={section}
      className="mt-3 flex min-w-0 flex-col overflow-hidden rounded-lg border bg-card"
      style={{ minHeight: ready ? undefined : reservedHeight }}
      aria-label="Interactive panel"
    >
      <header className="flex min-h-9 min-w-0 items-center gap-2 border-b px-3 py-1.5">
        <LayoutDashboardIcon
          className="size-3.5 shrink-0 text-primary"
          aria-hidden="true"
        />
        <span className="text-sm font-medium">Interactive view</span>
        <Badge variant="secondary">Read-only</Badge>
        <span className="ml-auto truncate text-xs text-muted-foreground tabular-nums">
          {snapshotLabel}
        </span>
      </header>
      {failure ? (
        <div className="flex min-w-0 flex-col items-start gap-3 p-3 [overflow-wrap:anywhere]">
          <Alert variant="destructive">
            <AlertCircleIcon />
            <AlertTitle>Interactive view unavailable</AlertTitle>
            <AlertDescription>{failure}</AlertDescription>
          </Alert>
          <p
            className="whitespace-pre-wrap text-sm leading-relaxed text-muted-foreground"
            aria-label="Interactive panel summary"
          >
            {fallbackText}
          </p>
          {documentValid && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => void activate()}
            >
              Try again
            </Button>
          )}
        </div>
      ) : (
        <div className="relative h-[26rem] shrink-0">
          {!ready && (
            <ScrollArea
              className="absolute inset-0"
              viewportProps={{
                tabIndex: 0,
                "aria-label": "Interactive panel summary",
              }}
            >
              <p className="whitespace-pre-wrap p-3 text-sm leading-relaxed text-muted-foreground [overflow-wrap:anywhere]">
                {fallbackText}
              </p>
            </ScrollArea>
          )}
          {mount && (
            <iframe
              key={mount.generationId}
              ref={frame}
              title="Interactive snapshot"
              src="/openui/panel.html"
              sandbox="allow-scripts"
              className={cn(
                "absolute inset-0 size-full border-0",
                !ready && "invisible",
              )}
              onLoad={sendMount}
              onError={() =>
                setFailure(
                  "The interactive panel asset is unavailable. The text summary remains available.",
                )
              }
            />
          )}
        </div>
      )}
      <footer
        className="flex min-h-8 min-w-0 items-center gap-2 border-t px-3 py-1.5 text-xs text-muted-foreground"
        aria-live={notice || actionPending ? "polite" : "off"}
      >
        {ready && !notice && !actionPending && (
          <CheckIcon className="size-3.5 shrink-0" aria-hidden="true" />
        )}
        <span className="min-w-0">{status}</span>
      </footer>
    </section>
  );
}
