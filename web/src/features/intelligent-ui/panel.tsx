import "./csp";
import {
  Component,
  useCallback,
  useLayoutEffect,
  useRef,
  type ReactNode,
} from "react";
import { createRoot, type Root } from "react-dom/client";
import { Renderer } from "@openuidev/react-lang";
import type { ParseResult } from "@openuidev/lang-core";
import { PanelFallback, PanelLoading } from "./PanelFeedback";
import {
  isPanelDocument,
  isPanelState,
  isRecord,
  type PanelEvent,
  type PanelEventType,
  type PanelMount,
  type PanelState,
} from "./types";
import { library, PanelRuntimeProvider } from "./library";
import "@/styles.css";
import "./panel.css";

declare const __VALIDATION_WORKER__: string;

type PanelBridgeWindow = {
  receivePanel?: (mount: unknown) => void;
  webkit?: {
    messageHandlers: { panel: { postMessage: (event: PanelEvent) => void } };
  };
};
const panelWindow = window as unknown as PanelBridgeWindow;
document.documentElement.dataset.platform = panelWindow.webkit
  ? "native"
  : "web";

const rootElement = document.getElementById("root");
if (!rootElement) throw new Error("OpenUI panel root is missing");
const root: Root = createRoot(rootElement);
let active: PanelMount | undefined;
let eventId = 0;
let worker: Worker | undefined;
let workerTimeout: ReturnType<typeof setTimeout> | undefined;

function send(type: PanelEventType, body: Record<string, unknown> = {}) {
  if (!active) return;
  const event: PanelEvent = {
    protocolVersion: 1,
    panelId: active.panel.panelId,
    generationId: active.generationId,
    eventId: ++eventId,
    type,
    body,
  };
  if (panelWindow.webkit)
    panelWindow.webkit.messageHandlers.panel.postMessage(event);
  else window.parent.postMessage(event, "*");
}

function stopValidation() {
  worker?.terminate();
  worker = undefined;
  if (workerTimeout !== undefined) clearTimeout(workerTimeout);
  workerTimeout = undefined;
}

function showFallback(reason: string) {
  stopValidation();
  root.render(
    <PanelFallback reason={reason} summary={active?.panel.fallbackText} />,
  );
  send("fallback", { reason: reason.slice(0, 512) });
}

function fallbackForUnknownMount() {
  root.render(
    <PanelFallback reason="The interactive panel document is missing or uses an unsupported version." />,
  );
}

function validateMount(value: unknown): value is PanelMount {
  if (
    !isRecord(value) ||
    Object.keys(value).some(
      (key) =>
        !["protocolVersion", "panel", "generationId", "state", "dark"].includes(
          key,
        ),
    ) ||
    value.protocolVersion !== 1 ||
    !isPanelDocument(value.panel) ||
    typeof value.generationId !== "string" ||
    value.generationId.length < 16 ||
    value.generationId.length > 128 ||
    typeof value.dark !== "boolean" ||
    !isPanelState(value.state, value.panel)
  )
    return false;
  try {
    return (
      new TextEncoder().encode(JSON.stringify(value)).byteLength <= 270_000
    );
  } catch {
    return false;
  }
}

function parseFailed(result: ParseResult | null): boolean {
  return (
    !result ||
    !result.root ||
    result.meta.incomplete ||
    result.meta.errors.some((error) => error.severity !== "warning") ||
    result.queryStatements.length > 0 ||
    result.mutationStatements.length > 0
  );
}

/** Reports the content height so the host can size the frame without a scrollbar. */
function contentHeight(element: HTMLElement): number {
  return Math.ceil(element.getBoundingClientRect().height);
}

function InnerPanel({ mount, source }: { mount: PanelMount; source: string }) {
  const failOnce = useRef(false);
  const flow = useRef<HTMLDivElement>(null);
  const reportedHeight = useRef<number>(undefined);
  const reportHeight = useCallback(() => {
    const element = flow.current;
    if (!element) return;
    const height = contentHeight(element);
    if (height === reportedHeight.current) return;
    reportedHeight.current = height;
    send("resize", { height });
  }, []);
  // Runs after the rendered children commit, so the first height is real.
  useLayoutEffect(() => {
    const element = flow.current;
    if (!element) return;
    reportHeight();
    send("ready");
    const observer = new ResizeObserver(reportHeight);
    observer.observe(element);
    return () => observer.disconnect();
  }, [reportHeight]);
  const stateChanged = useCallback(
    (raw: Record<string, unknown>) => {
      // useStateField stores edits as { value, componentType }; initial values
      // remain primitives until edited.
      const field = (key: string) => {
        const value = raw[key];
        return isRecord(value) && Object.hasOwn(value, "value")
          ? value.value
          : value;
      };
      const filter = field("$filter");
      const state: PanelState = {
        filter: typeof filter === "string" ? filter : "all",
        sort: field("$sort") === "status" ? "status" : "name",
        reviewed: field("$reviewed") === true,
      };
      if (isPanelState(state, mount.panel)) send("stateChanged", { state });
    },
    [mount],
  );
  const fail = useCallback((reason: string) => {
    if (failOnce.current) return;
    failOnce.current = true;
    showFallback(reason);
  }, []);

  return (
    <PanelRuntimeProvider panel={mount.panel}>
      <div ref={flow} className="panel-flow">
        <Renderer
          key={`${mount.panel.panelId}-${mount.panel.sourceHash}-${mount.generationId}`}
          response={source}
          library={library}
          initialState={{
            $filter: mount.state.filter,
            $sort: mount.state.sort,
            $reviewed: mount.state.reviewed,
          }}
          publishObservability={false}
          onStateUpdate={stateChanged}
          onAction={(event) => {
            if (event.type !== "OpenEntity" || !isRecord(event.params)) return;
            const actionId = event.params.actionId;
            if (
              typeof actionId === "string" &&
              mount.panel.actions.some((action) => action.id === actionId)
            )
              send("openEntity", { actionId });
          }}
          onParseResult={(result) => {
            if (parseFailed(result)) fail("The renderer rejected this panel.");
          }}
          onError={(errors) => {
            if (errors.some((error) => error.severity !== "warning"))
              fail("The renderer rejected this panel.");
          }}
        />
      </div>
    </PanelRuntimeProvider>
  );
}

class PanelErrorBoundary extends Component<
  { children: ReactNode },
  { failed: boolean }
> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  componentDidCatch() {
    send("fallback", {
      reason: "The interactive renderer stopped unexpectedly.",
    });
  }

  render() {
    return this.state.failed ? (
      <PanelFallback
        reason="The interactive renderer stopped unexpectedly."
        summary={active?.panel.fallbackText}
      />
    ) : (
      this.props.children
    );
  }
}

function receivePanel(value: unknown) {
  stopValidation();
  if (!validateMount(value)) {
    active = undefined;
    fallbackForUnknownMount();
    return;
  }
  active = value;
  eventId = 0;
  document.documentElement.classList.toggle("dark", value.dark);
  // A transparent frame only stays transparent when its scheme matches the host.
  document.documentElement.style.colorScheme = value.dark ? "dark" : "light";
  root.render(
    <PanelErrorBoundary key={value.generationId}>
      <PanelLoading label="Preparing interactive view…" />
    </PanelErrorBoundary>,
  );
  const url = URL.createObjectURL(
    new Blob([__VALIDATION_WORKER__], { type: "text/javascript" }),
  );
  worker = new Worker(url);
  URL.revokeObjectURL(url);
  const generationId = value.generationId;
  workerTimeout = setTimeout(() => {
    if (active?.generationId === generationId)
      showFallback("Panel validation exceeded its time limit.");
  }, 2000);
  worker.onerror = () => {
    if (active?.generationId === generationId)
      showFallback("Panel validation is unavailable.");
  };
  worker.onmessage = (event: MessageEvent<unknown>) => {
    if (active?.generationId !== generationId) return;
    stopValidation();
    if (
      !isRecord(event.data) ||
      event.data.ok !== true ||
      typeof event.data.source !== "string" ||
      event.data.source.length > 65_536
    ) {
      showFallback(
        isRecord(event.data) && typeof event.data.error === "string"
          ? event.data.error
          : "Panel validation failed.",
      );
      return;
    }
    root.render(
      <PanelErrorBoundary key={generationId}>
        <InnerPanel mount={value} source={event.data.source} />
      </PanelErrorBoundary>,
    );
  };
  worker.postMessage({ panel: value.panel });
}

panelWindow.receivePanel = receivePanel;
window.addEventListener("message", (event: MessageEvent<unknown>) => {
  if (!panelWindow.webkit && event.source === window.parent)
    receivePanel(event.data);
});
