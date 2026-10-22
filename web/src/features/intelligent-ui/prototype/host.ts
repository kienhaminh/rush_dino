import {
  validEvent,
  type Mount,
  type PanelEvent,
  type Fixture,
} from "./fixtures";
import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { HostControls } from "./HostControls";
import "./prototype.css";

const frames = document.getElementById("frames")!;
const status = document.getElementById("status")!;
const state = new Map<string, Record<string, unknown>>();
const mounts = new Map<
  Window,
  { mount: Mount; lastEvent: number; start: number }
>();
const samples: Record<string, unknown>[] = [];
let count = 1;
let fixture: Fixture = "dashboard";
let dark = false;
const controls = createRoot(document.getElementById("controls")!);
function mountPanels() {
  mounts.clear();
  frames.replaceChildren();
  document.documentElement.classList.toggle("dark", dark);
  for (let i = 0; i < count; i++) {
    const panelId = `panel-${i}`;
    const mount: Mount = {
      protocolVersion: 1,
      panelId,
      generationId: crypto.randomUUID(),
      fixture,
      state: state.get(`${panelId}/${fixture}`) ?? {},
      dark,
    };
    const frame = document.createElement("iframe");
    frame.title = `Intelligent UI ${i + 1}`;
    frame.sandbox.add("allow-scripts");
    frame.src = "panel.html";
    frames.append(frame);
    mounts.set(frame.contentWindow!, {
      mount,
      lastEvent: 0,
      start: performance.now(),
    });
    frame.onload = () => frame.contentWindow?.postMessage(mount, "*");
  }
  status.textContent = count ? "Preparing panels…" : "No panel mounted";
}
function renderControls() {
  controls.render(
    createElement(HostControls, {
      count,
      fixture,
      onCountChange: (nextCount) => {
        count = nextCount;
        mountPanels();
        renderControls();
      },
      onFixtureChange: (nextFixture) => {
        fixture = nextFixture;
        mountPanels();
        renderControls();
      },
    }),
  );
}
window.addEventListener("message", (event) => {
  const entry = mounts.get(event.source as Window);
  if (
    !entry ||
    !validEvent(event.data, entry.mount) ||
    event.data.eventId <= entry.lastEvent
  )
    return;
  const e: PanelEvent = event.data;
  entry.lastEvent = e.eventId;
  if (
    e.type === "stateChanged" &&
    e.body.state &&
    typeof e.body.state === "object"
  ) {
    state.set(
      `${entry.mount.panelId}/${entry.mount.fixture}`,
      e.body.state as Record<string, unknown>,
    );
  }
  if (e.type === "openEntity" && e.body.entityId === "sample-project")
    status.textContent =
      "Host accepted: sample project (prototype navigation only)";
  if (e.type === "fallback") status.textContent = "Text fallback shown";
  if (e.type === "rendered") {
    samples.push({
      ...e.body,
      hostMs: performance.now() - entry.start,
      panelId: e.panelId,
    });
    status.textContent = `Panel ready · ${Math.round(Number(e.body.elapsedMs))} ms parse + DOM`;
  }
  document.getElementById("state")!.textContent = JSON.stringify(
    Object.fromEntries(state),
  );
});
document.getElementById("remount")!.addEventListener("click", mountPanels);
document.getElementById("theme")!.addEventListener("click", () => {
  dark = !dark;
  mountPanels();
});
document.getElementById("export")!.addEventListener("click", () => {
  const url = URL.createObjectURL(
    new Blob(
      [JSON.stringify({ userAgent: navigator.userAgent, samples }, null, 2)],
      { type: "application/json" },
    ),
  );
  const a = document.createElement("a");
  a.href = url;
  a.download = "openui-web-metrics.json";
  a.click();
  URL.revokeObjectURL(url);
});
renderControls();
mountPanels();
