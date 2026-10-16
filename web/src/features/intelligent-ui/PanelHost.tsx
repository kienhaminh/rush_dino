import { useCallback, useEffect, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { AlertCircleIcon, ArrowUpRightIcon, CheckIcon } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { PanelLoading } from "./PanelFeedback";
import { cn } from "@/lib/utils";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Sheet,
  SheetClose,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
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
  fallbackText?: string;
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

function panelReadyResponse(value: unknown, panel: PanelDocument) {
  return isPanelStateResponse(value, panel);
}

export function PanelHost({
  panel,
  conversationId = "desktop",
  messageId,
  fallbackText: fallbackTextOverride,
}: Props) {
  const navigate = useNavigate();
  const [open, setOpen] = useState(false);
  const openRef = useRef(false);
  const [mount, setMount] = useState<PanelMount | null>(null);
  const [busy, setBusy] = useState(false);
  const [ready, setReady] = useState(false);
  const [notice, setNotice] = useState("");
  const [failure, setFailure] = useState("");
  const [actionPending, setActionPending] = useState(false);
  const mounted = useRef(false);
  const sequence = useRef(0);
  const mountedGeneration = useRef<string | null>(null);
  const lastEventId = useRef(0);
  const readyRef = useRef(false);
  const actionInFlight = useRef(false);
  const frame = useRef<HTMLIFrameElement>(null);
  const queue = useRef<WriteQueue>({
    pending: null,
    version: 0,
    runner: null,
  });
  const fallbackText =
    (typeof fallbackTextOverride === "string" && fallbackTextOverride) ||
    (typeof panel?.fallbackText === "string" && panel.fallbackText) ||
    "An interactive summary is available for this message.";
  const documentValid = isPanelDocument(panel);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      openRef.current = false;
      sequence.current += 1;
      mountedGeneration.current = null;
    };
  }, []);

  const close = useCallback(() => {
    openRef.current = false;
    sequence.current += 1;
    mountedGeneration.current = null;
    setOpen(false);
    setMount(null);
    setReady(false);
    readyRef.current = false;
  }, []);

  const mountPanel = useCallback(
    (state: PanelState) => {
      if (!mounted.current || !openRef.current) return;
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
    if (openRef.current) mountPanel(latest.values);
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

  const openPanel = useCallback(async () => {
    sequence.current += 1;
    const currentSequence = sequence.current;
    openRef.current = true;
    setOpen(true);
    mountedGeneration.current = null;
    setMount(null);
    setReady(false);
    readyRef.current = false;
    setFailure("");
    setNotice("");
    setBusy(true);
    if (!documentValid) {
      setFailure("This interactive panel uses an unsupported version.");
      setBusy(false);
      return;
    }
    try {
      const actualHash = await sha256Hex(panel.source);
      if (actualHash !== panel.sourceHash) {
        if (mounted.current && sequence.current === currentSequence)
          setFailure("This interactive panel could not be verified.");
        return;
      }
      const pending = queue.current.runner;
      if (pending) await pending;
      if (
        !mounted.current ||
        sequence.current !== currentSequence ||
        !openRef.current
      )
        return;
      const saved = await chatApi.panelState(
        conversationId,
        messageId,
        panel.panelId,
      );
      if (
        !mounted.current ||
        sequence.current !== currentSequence ||
        !openRef.current
      )
        return;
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
      if (
        mounted.current &&
        sequence.current === currentSequence &&
        openRef.current
      )
        setFailure(
          "The interactive view could not be loaded. The text summary remains available.",
        );
    } finally {
      if (mounted.current && sequence.current === currentSequence)
        setBusy(false);
    }
  }, [conversationId, documentValid, messageId, mountPanel, panel]);

  const handleEntityAction = useCallback(
    async (actionId: string, generationId: string) => {
      const action = panel.actions.find(
        (candidate) => candidate.id === actionId,
      );
      const actionSequence = sequence.current;
      const isCurrentAction = () =>
        mounted.current &&
        openRef.current &&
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
        close();
        navigate(routeForAction(action));
      } catch {
        if (isCurrentAction())
          setNotice("The requested item could not be opened.");
      } finally {
        actionInFlight.current = false;
        if (mounted.current) setActionPending(false);
      }
    },
    [close, conversationId, messageId, navigate, panel],
  );

  useEffect(() => {
    if (!open || !mount || ready || failure) return;
    const timer = window.setTimeout(() => {
      if (!readyRef.current)
        setFailure(
          "The interactive view did not finish loading. The text summary remains available.",
        );
    }, 10_000);
    return () => window.clearTimeout(timer);
  }, [failure, mount, open, ready]);

  useEffect(() => {
    if (!mount || !open) return;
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
  }, [enqueueState, handleEntityAction, mount, open]);

  const sendMount = () => {
    if (!mount) return;
    frame.current?.contentWindow?.postMessage(mount, "*");
  };

  return (
    <section className="mt-3 grid gap-2" aria-label="Interactive panel">
      <p className="whitespace-pre-wrap text-sm text-muted-foreground [overflow-wrap:anywhere]">
        {fallbackText}
      </p>
      <div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={!documentValid}
          onClick={() => void openPanel()}
        >
          Open interactive view
          <ArrowUpRightIcon data-icon="inline-end" aria-hidden="true" />
        </Button>
      </div>
      <Sheet
        open={open}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) close();
        }}
      >
        <SheetContent
          side="right"
          showCloseButton={false}
          className="flex h-dvh max-h-dvh min-h-0 min-w-0 flex-col gap-0 overflow-hidden p-0 data-[side=right]:w-full data-[side=right]:sm:max-w-[42rem]"
        >
          <SheetHeader className="shrink-0 border-b px-4 py-4 sm:px-6">
            <div className="flex items-start justify-between gap-4">
              <div className="flex min-w-0 flex-col gap-2">
                <div className="flex flex-wrap items-center gap-2">
                  <SheetTitle>Interactive view</SheetTitle>
                  <Badge variant="secondary">Read-only</Badge>
                </div>
                <SheetDescription>
                  {Number.isFinite(Date.parse(panel.snapshotAt))
                    ? `Snapshot from ${new Date(panel.snapshotAt).toLocaleString()}`
                    : "A saved view of your workspace"}
                </SheetDescription>
              </div>
              <SheetClose
                render={<Button type="button" variant="ghost" size="sm" />}
                onClick={close}
              >
                Close
              </SheetClose>
            </div>
          </SheetHeader>
          <div className="relative min-h-0 flex-1 overflow-hidden">
            {busy ? (
              <PanelLoading />
            ) : failure ? (
              <ScrollArea
                className="h-full"
                viewportProps={{
                  tabIndex: 0,
                  "aria-label": "Interactive panel summary",
                }}
              >
                <div className="flex min-w-0 flex-col items-start gap-4 p-6 [overflow-wrap:anywhere]">
                  <Alert variant="destructive">
                    <AlertCircleIcon />
                    <AlertTitle>Interactive view unavailable</AlertTitle>
                    <AlertDescription>{failure}</AlertDescription>
                  </Alert>
                  <p className="whitespace-pre-wrap text-sm leading-relaxed text-muted-foreground">
                    {fallbackText}
                  </p>
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => void openPanel()}
                  >
                    Try again
                  </Button>
                </div>
              </ScrollArea>
            ) : mount ? (
              <>
                {!ready && <PanelLoading label="Preparing interactive view…" />}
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
              </>
            ) : (
              <PanelLoading label="Preparing interactive view…" />
            )}
          </div>
          <SheetFooter className="shrink-0 border-t px-5 py-3">
            <div className="flex min-h-8 w-full items-center justify-between gap-3">
              <p
                className="flex min-w-0 items-center gap-2 text-xs text-muted-foreground"
                role="status"
                aria-live="polite"
              >
                {ready && !notice && !actionPending && (
                  <CheckIcon className="size-3.5 shrink-0" aria-hidden="true" />
                )}
                {notice ||
                  (actionPending
                    ? "Opening item…"
                    : ready
                      ? "Panel ready"
                      : "")}
              </p>
              <Button type="button" variant="outline" onClick={close}>
                Close
              </Button>
            </div>
          </SheetFooter>
        </SheetContent>
      </Sheet>
    </section>
  );
}
