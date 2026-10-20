import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { ScenarioPage } = await import("./ScenarioPage");
const {
  draftAt,
  drafts,
  events,
  progressMessages,
  sessionLanes,
  telegramChats,
} = await import("./conversationScript");
const { backendStages, backendSteps } = await import("./backendScript");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("shows the finished conversation on the Mac app, the web and Telegram", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  await act(async () =>
    root.render(
      <MemoryRouter initialEntries={["/scenarios"]}>
        <ScenarioPage />
      </MemoryRouter>,
    ),
  );

  const [desktop, web, phone] = [...host.querySelectorAll("figure")];
  expect(
    [...host.querySelectorAll("figcaption")].map(
      (caption) => caption.firstChild?.textContent,
    ),
  ).toEqual(["Mac app ", "Web ", "Telegram "]);
  expect(
    [...host.querySelectorAll(".scenario-chapters button")].map((button) => [
      button.textContent,
      button.getAttribute("aria-pressed"),
    ]),
  ).toEqual([
    ["Mac app", "false"],
    ["Web", "false"],
    ["Telegram", "false"],
    ["Group", "false"],
    ["Orchestrate", "true"],
  ]);

  // The Mac app and the web share the Main conversation.
  for (const surface of [desktop!, web!]) {
    expect(surface.querySelectorAll(".thinking-trace")).toHaveLength(2);
    // A wide chat drops the answer box and draws the chart inline.
    expect(surface.querySelectorAll(".streaming-answer.open")).toHaveLength(2);
    expect(surface.querySelectorAll(".answer-chart")).toHaveLength(1);
  }
  expect(
    [...desktop!.querySelectorAll(".scenario-mac-row")].map(
      (row) => row.textContent,
    ),
  ).toEqual([
    "Main",
    "Telegram · Direct",
    ...sessionLanes.slice(1).map((lane) => `↳ ${lane.name}`),
    "Telegram · Release team",
  ]);
  // A Telegram run asks on the phone, never in the Mac app.
  expect(desktop!.querySelector(".chat-question")).toBeNull();
  expect(web!.querySelector(".scenario-address")?.textContent).toBe(
    "localhost:3001/#/chat",
  );

  // The phone ends back in the direct chat with the orchestrator's summary.
  expect(phone!.querySelector(".scenario-tg-title b")?.textContent).toBe(
    "RushDino",
  );
  expect(phone!.querySelectorAll(".scenario-tg-message")).toHaveLength(
    telegramChats.direct.messages.length,
  );

  // Every session the orchestrator started has finished.
  expect(
    [...host.querySelectorAll(".scenario-lane-status")].map(
      (status) => status.textContent,
    ),
  ).toEqual(sessionLanes.map(() => "Done"));
  expect(host.querySelectorAll(".scenario-lane-message.sent")).toHaveLength(
    progressMessages.length,
  );

  // Behind the scenes lists every backend step, the last one lit.
  expect(host.querySelectorAll(".scenario-stage-node")).toHaveLength(
    backendStages.length,
  );
  expect(host.querySelector(".scenario-stage-node.active b")?.textContent).toBe(
    "Deliver",
  );
  expect(host.querySelectorAll(".scenario-backend-log li")).toHaveLength(
    backendSteps.length,
  );
  expect(host.querySelectorAll(".scenario-events li.past")).toHaveLength(
    events.length,
  );

  await act(async () => root.unmount());
});

test("types each draft into its composer before it is sent", () => {
  const telegram = drafts[2]!;
  const middle = (telegram.from + telegram.to) / 2;
  expect(draftAt("telegram", middle)).toBe(
    telegram.text.slice(0, Math.ceil(telegram.text.length / 2)),
  );
  expect(draftAt("telegram", telegram.to)).toBe("");
  expect(draftAt("desktop", middle)).toBe("");
  // Dino asks in plain words and your next message is the go-ahead.
  const [, question, reply] = telegramChats.direct.messages;
  expect(question!.from).toBe("dino");
  expect(question!.text).not.toContain("desktop app");
  expect(reply!.from).toBe("you");
  expect(drafts.some((draft) => draft.text === reply!.text)).toBe(true);
  // The bot isn't "typing…" while it waits for that message.
  expect(
    telegramChats.direct.typing.some(
      ([from, to]) => reply!.at - 1 >= from && reply!.at - 1 < to,
    ),
  ).toBe(false);
});

test("walks every turn through receive, admit, prompt, model and save", () => {
  for (const surface of ["desktop", "web", "telegram"] as const) {
    const stages = new Set(
      backendSteps
        .filter((step) => step.surface === surface)
        .map((step) => step.stage),
    );
    for (const stage of ["ingress", "lane", "context", "model", "persist"])
      expect(stages.has(stage as never)).toBe(true);
  }
  // Not built yet: shaping the reply for each surface, the Telegram wait
  // and resume, and the orchestrator's sessions and progress messages.
  const planned = backendSteps.filter((step) => step.planned);
  expect(new Set(planned.map((step) => step.stage))).toEqual(
    new Set(["context", "wait", "ingress", "deliver", "sessions"]),
  );
  for (const surface of ["desktop", "web", "telegram"] as const)
    expect(
      planned.some(
        (step) => step.surface === surface && step.stage === "context",
      ),
    ).toBe(true);
  const times = backendSteps.map((step) => step.at);
  expect(times).toEqual([...times].sort((a, b) => a - b));
});
