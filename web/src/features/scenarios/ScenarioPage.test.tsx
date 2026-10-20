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
  group,
  progressMessages,
  sessionLanes,
  telegramChats,
} = await import("./conversationScript");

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
  // Stop lives in the composer, and only while Dino runs.
  expect(host.querySelector(".scenario-send.stop")).toBeNull();
  expect(
    host.querySelector(".streaming-answer button[aria-label='Stop']"),
  ).toBeNull();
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
    // Each answer shows what its case needs: the test run has no sources,
    // the research cites three in the text, and Dino offers the next step in its
    // own words instead of follow-up buttons.
    const [testRun, research] = [
      ...surface.querySelectorAll(".streaming-answer"),
    ];
    expect(testRun!.querySelector(".answer-sources")).toBeNull();
    // A wide chat cites in the text and shows no source cards.
    expect(research!.querySelector(".answer-sources")).toBeNull();
    expect(research!.querySelectorAll(".answer-cite")).toHaveLength(3);
    expect(surface.querySelector(".answer-follow-ups")).toBeNull();
    expect(research!.textContent).toContain(
      "Want me to open a pull request with the fix?",
    );
    expect(
      [...surface.querySelectorAll(".thinking-label")].some((label) =>
        label.textContent?.startsWith("Thought for"),
      ),
    ).toBe(false);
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

  await act(async () => root.unmount());
});

test("opens a Telegram chat or a session as a log with Dino's traces", async () => {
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
  const phoneChat = () =>
    phone!.querySelector(".scenario-tg-title b")?.textContent;
  const open = async (surface: Element, name: string) => {
    const row = [...surface.querySelectorAll("button")].find(
      (button) => button.textContent === name,
    )!;
    await act(async () => row.click());
  };
  const labels = (surface: Element) =>
    [...surface.querySelectorAll(".thinking-label")].map(
      (label) => label.textContent,
    );

  await open(desktop!, "Telegram · Direct");
  expect(desktop!.querySelector("figcaption span")?.textContent).toBe(
    "Telegram · Direct",
  );
  const log = desktop!.querySelector(".scenario-channel")!;
  // Each run's trace is cut where a message lands mid-run, so every part
  // sits between the messages around it.
  const { channels } = await import("./channelScript");
  expect(log.querySelectorAll(".thinking-trace")).toHaveLength(
    channels.direct!.items.filter((item) => item.kind === "run").length,
  );
  const order = [...log.children].map((child) =>
    child.classList.contains("thinking-trace")
      ? "trace"
      : child.classList.contains("scenario-channel-in")
        ? "in"
        : child.classList.contains("scenario-channel-out")
          ? "out"
          : "log",
  );
  // The guide fix: the ask, your answer, the commit, then your steer
  // joins the run and Dino pushes before it replies.
  expect(order.slice(0, 9)).toEqual([
    "log",
    "in",
    "trace",
    "out",
    "in",
    "trace",
    "in",
    "trace",
    "out",
  ]);
  const steer = [...log.querySelectorAll(".scenario-channel-in")].find((item) =>
    item.textContent?.includes("Push it too"),
  )!;
  expect(steer.textContent).toContain("steered the run");
  expect(labels(log)).toContain("Read your message");
  expect(labels(log)).toEqual(
    expect.arrayContaining([
      "Edited 1 file",
      "Got your answer",
      "Read your message",
      "Started 2 sessions",
      "Checked the sessions",
      "Messaged a session",
    ]),
  );
  // Every message in and out is logged with where it went.
  expect(log.querySelectorAll(".scenario-channel-out")).toHaveLength(
    telegramChats.direct.messages.filter((message) => message.from === "dino")
      .length,
  );
  expect(log.querySelector(".scenario-channel-out")?.textContent).toContain(
    "Sent to Telegram",
  );
  // You reply from Telegram, not here.
  expect(desktop!.querySelector(".scenario-composer")?.textContent).toBe(
    "Reply from Telegram",
  );
  // The web keeps its own place: still on Main.
  expect(web!.querySelector(".scenario-channel")).toBeNull();

  // A session runs from the direct chat, so the phone stays there.
  await open(desktop!, "↳ Tests");
  expect(phoneChat()).toBe("RushDino");
  expect(desktop!.querySelectorAll(".thinking-trace")).toHaveLength(2);
  expect(labels(desktop!)).toContain("Command failed");

  // Opening a Telegram chat on the web opens it on the phone too.
  await open(web!, "Telegram · Release team");
  expect(phoneChat()).toBe("Release team");
  expect(phone!.querySelectorAll(".scenario-tg-message")).toHaveLength(
    telegramChats.group.messages.length,
  );
  // Dino sums up what the teammate found in its own words.
  expect(telegramChats.group.messages.at(-1)!.text).not.toContain("pocket-rex");
  // Dino asks a teammate, whose own steps fold into a count once it is done.
  expect(labels(web!)).toContain("pocket-rex finished");
  const team = web!.querySelector(".thinking-team")!;
  expect(team.textContent).toContain("Done · 3 steps");
  await act(async () =>
    team.querySelector<HTMLButtonElement>(".thinking-team-head")!.click(),
  );
  expect(
    [...team.querySelectorAll(".thinking-team-steps li")].map(
      (step) => step.textContent,
    ),
  ).toEqual([
    "Called GitHublist_workflow_runs",
    "Fetched 1 pagegithub.com",
    "Read 1 filereport.xml",
  ]);
  expect(web!.querySelector(".scenario-channel")?.textContent).toContain(
    "Not addressed to RushDino",
  );

  // When the scenario moves on to type in the group, the phone follows it
  // there, even with Direct open, and the draft goes into the group chat.
  await open(desktop!, "Telegram · Direct");
  const slider = host.querySelector<HTMLInputElement>(
    'input[aria-label="Scenario time"]',
  )!;
  const typing = drafts.find((draft) => draft.to === group.sent)!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    )!.set!.call(slider, String(Math.round((typing.from + typing.to) / 2)));
    slider.dispatchEvent(new Event("input", { bubbles: true }));
  });
  expect(phoneChat()).toBe("Release team");
  expect(phone!.querySelector(".scenario-composer-text")?.textContent).not.toBe(
    "",
  );
  expect(typing.text).toContain("@rushdino_bot");

  await act(async () => root.unmount());
});

test("steps the timeline from event to event and pauses there", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  await act(async () =>
    root.render(
      <MemoryRouter initialEntries={["/scenarios"]}>
        <ScenarioPage />
      </MemoryRouter>,
    ),
  );
  const button = (name: string) =>
    host.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`)!;
  const slider = host.querySelector<HTMLInputElement>(
    'input[aria-label="Scenario time"]',
  )!;
  const { scenarioMarks } = await import("./timelineMarks");
  // The page opens at the end: nothing comes next.
  expect(Number(slider.value)).toBe(Number(slider.max));
  expect(button("Next event").disabled).toBe(true);

  // Drag back to the start, then step forward one event at a time.
  await act(async () => {
    const setter = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    )!.set!;
    setter.call(slider, "0");
    slider.dispatchEvent(new Event("input", { bubbles: true }));
  });
  expect(Number(slider.value)).toBe(0);
  expect(button("Previous event").disabled).toBe(true);
  await act(async () => button("Next event").click());
  expect(Number(slider.value)).toBe(scenarioMarks[1]);
  await act(async () => button("Next event").click());
  expect(Number(slider.value)).toBe(scenarioMarks[2]);
  await act(async () => button("Previous event").click());
  expect(Number(slider.value)).toBe(scenarioMarks[1]);
  // Stepping pauses the replay so the moment stays on screen.
  expect(host.querySelector(".scenario-bar button")?.textContent).toBe(
    "Resume",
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
