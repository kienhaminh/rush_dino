import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type RefObject,
} from "react";
import { useNavigate } from "react-router-dom";
import { exactKeys, validPanelEvent } from "./bridge";
import { PanelShell, PanelUnavailable } from "./PanelShell";
import { cn } from "@/lib/utils";
import { ApiError } from "@/lib/http";
import { chatApi } from "../chat/api";
import {
  isPanelDocument,
  isPanelStateResponse,
  isRecord,
  sha256Hex,
  type PanelAction,
  type PanelDocument,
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
  const [frameHeight, setFrameHeight] = useState<{
    generationId: string;
    height: number;
  }>();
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
        case "resize":
          setFrameHeight({
            generationId: mount.generationId,
            height: event.data.body.height as number,
          });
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

  const status =
    notice ||
    (actionPending
      ? "Opening item…"
      : ready
        ? "Panel ready"
        : mount && !failure
          ? "Preparing interactive view…"
          : "Read-only snapshot");

  const height =
    mount && frameHeight?.generationId === mount.generationId
      ? frameHeight.height
      : undefined;
  const revealed = ready && height !== undefined;

  return (
    <PanelShell
      sectionRef={section}
      status={status}
      notice={notice || (actionPending ? "Opening item…" : "")}
      announce={Boolean(notice || actionPending)}
      style={{ minHeight: revealed ? undefined : reservedHeight }}
    >
      {failure ? (
        <PanelUnavailable
          reason={failure}
          summary={fallbackText}
          onRetry={documentValid ? () => void activate() : undefined}
        />
      ) : (
        <div className="relative shrink-0" style={{ height }}>
          {!revealed && (
            <p
              className="whitespace-pre-wrap text-muted-foreground [overflow-wrap:anywhere]"
              aria-label="Interactive panel summary"
            >
              {fallbackText}
            </p>
          )}
          {mount && (
            <iframe
              key={mount.generationId}
              ref={frame}
              title="Interactive snapshot"
              src="/openui/panel.html"
              sandbox="allow-scripts"
              className={cn(
                "absolute inset-0 size-full border-0 bg-transparent",
                !revealed && "invisible",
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
    </PanelShell>
  );
}
