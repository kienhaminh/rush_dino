import { createRoot } from "react-dom/client";
import { Renderer } from "@openuidev/react-lang";
import { ScrollArea } from "../../../components/ui/scroll-area";
import { library } from "./library";
import { RenderReady } from "./RenderReady";
import { fixtures, fallback, type Mount, type PanelEvent } from "./fixtures";
import "./prototype.css";

declare const __PARSE_WORKER__: string;
declare global {
  interface Window {
    receivePanel?: (mount: Mount) => void;
    webkit?: {
      messageHandlers: { panel: { postMessage: (event: PanelEvent) => void } };
    };
  }
}
const root = createRoot(document.getElementById("root")!);
let active: Mount | undefined;
let eventId = 0;
let worker: Worker | undefined;
let timeout: ReturnType<typeof setTimeout> | undefined;
function send(type: PanelEvent["type"], body: Record<string, unknown>) {
  if (!active) return;
  const event: PanelEvent = {
    protocolVersion: 1,
    panelId: active.panelId,
    generationId: active.generationId,
    eventId: ++eventId,
    type,
    body,
  };
  if (window.webkit) window.webkit.messageHandlers.panel.postMessage(event);
  else window.parent.postMessage(event, "*");
}
function showFallback(reason: string) {
  root.render(
    <article role="alert">
      <h1>Text summary</h1>
      <p>{fallback}</p>
      <p className="muted">{reason}</p>
    </article>,
  );
  send("fallback", { reason });
}
window.receivePanel = (mount: Mount) => {
  if (
    !mount ||
    typeof mount !== "object" ||
    mount.protocolVersion !== 1 ||
    !Object.hasOwn(fixtures, mount.fixture) ||
    typeof mount.panelId !== "string" ||
    typeof mount.generationId !== "string" ||
    !mount.state ||
    JSON.stringify(mount).length > 8192
  )
    return;
  worker?.terminate();
  clearTimeout(timeout);
  active = mount;
  eventId = 0;
  document.documentElement.classList.toggle("dark", mount.dark);
  const started = performance.now();
  root.render(<p>Preparing panel…</p>);
  const url = URL.createObjectURL(
    new Blob([__PARSE_WORKER__], { type: "text/javascript" }),
  );
  worker = new Worker(url);
  URL.revokeObjectURL(url);
  const fail = (reason: string) => {
    worker?.terminate();
    clearTimeout(timeout);
    showFallback(reason);
  };
  timeout = setTimeout(
    () => fail("Parser exceeded the prototype time budget"),
    2000,
  );
  worker.onerror = () => fail("Parser unavailable");
  worker.onmessage = (event) => {
    worker?.terminate();
    clearTimeout(timeout);
    if (!event.data.ok) {
      showFallback(event.data.error);
      return;
    }
    root.render(
      <ScrollArea className="panel-scroll" viewportProps={{ tabIndex: 0 }}>
        <Renderer
          key={mount.generationId}
          response={fixtures[mount.fixture]}
          library={library}
          initialState={mount.state}
          publishObservability={false}
          onStateUpdate={(state) => send("stateChanged", { state })}
          onAction={(event) => {
            if (
              event.type === "openEntity" &&
              event.params?.entityId === "sample-project"
            )
              send("openEntity", { entityId: "sample-project" });
          }}
          onError={(errors) => {
            if (errors.some((e) => e.severity !== "warning"))
              showFallback("Renderer rejected this panel");
          }}
        />
        <RenderReady
          onReady={() => {
            if (active?.generationId === mount.generationId)
              send("rendered", {
                elapsedMs: performance.now() - started,
                bootMs: performance.now(),
                fixture: mount.fixture,
                measurement: "dom-commit",
                visibility: document.visibilityState,
              });
          }}
        />
      </ScrollArea>,
    );
  };
  worker.postMessage({
    source: fixtures[mount.fixture],
    schema: library.toJSONSchema(),
  });
};
window.addEventListener("message", (event) => {
  if (!window.webkit && event.source === window.parent)
    window.receivePanel?.(event.data);
});
