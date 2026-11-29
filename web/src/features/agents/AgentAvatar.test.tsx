import { expect, test } from "bun:test";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { type AgentActivity, agentKeys } from "./api";
import { AgentAvatar } from "./AgentAvatar";
import {
  BOT_AVATAR_COLORS,
  BOT_AVATAR_EXPRESSIONS,
  BOT_AVATAR_SHAPES,
  deriveBotVisualState,
  outcomeShownUntil,
  resolveBotAvatar,
} from "./botAvatarData";

test("peer bots render deterministic procedural SVG avatars without network fetches", () => {
  expect(BOT_AVATAR_SHAPES.length).toBe(8);
  expect(BOT_AVATAR_EXPRESSIONS.length).toBe(16);
  expect(BOT_AVATAR_COLORS.length).toBe(12);

  const first = renderToStaticMarkup(<AgentAvatar id="rex" size={44} />);
  const second = renderToStaticMarkup(<AgentAvatar id="rex" size={44} />);
  expect(first).toBe(second);
  expect(first).toContain("<svg");
  expect(first).toContain('aria-hidden="true"');
  expect(first).toContain("width:44px");
});

test("explicit avatar choices and live mood overlays render deterministically", () => {
  const custom = resolveBotAvatar("rex", {
    shape: "hexagon",
    expression: "excited",
    color: "red",
  });
  expect(custom.shape).toBe("hexagon");
  expect(custom.expression).toBe("excited");
  expect(custom.color.id).toBe("red");

  const waitingMarkup = renderToStaticMarkup(
    <AgentAvatar
      id="scout"
      avatar={{ shape: "droplet", expression: "curious", color: "blue" }}
      mood="waiting_approval"
      pendingApprovalCount={1}
      size={36}
    />,
  );
  expect(waitingMarkup).toContain('data-state="notification"');
  expect(waitingMarkup).toContain("bot-avatar-notification");

  const blockedMarkup = renderToStaticMarkup(
    <AgentAvatar id="scout" mood="blocked" size={36} />,
  );
  expect(blockedMarkup).toContain('data-state="blocked"');
  expect(blockedMarkup).toContain('data-kind="blocked"');

  expect(deriveBotVisualState({ mood: "collaborating" })).toBe("orbit");
  expect(deriveBotVisualState({ mood: "researching" })).toBe("thinking");
  expect(deriveBotVisualState({ mood: "idle", outcome: "success" })).toBe(
    "done",
  );
  expect(deriveBotVisualState({ mood: "idle", outcome: "failed" })).toBe(
    "failed",
  );
});

test("all 16 expressions and all 8 shapes render distinct SVG geometry", () => {
  const expressionMarkups = BOT_AVATAR_EXPRESSIONS.map((expression) =>
    renderToStaticMarkup(
      <AgentAvatar
        id="rex"
        avatar={{ shape: "circle", expression, color: "blue" }}
        size={36}
      />,
    ),
  );
  expect(new Set(expressionMarkups).size).toBe(16);

  const shapeMarkups = BOT_AVATAR_SHAPES.map((shape) =>
    renderToStaticMarkup(
      <AgentAvatar
        id="rex"
        avatar={{ shape, expression: "neutral", color: "blue" }}
        size={36}
      />,
    ),
  );
  expect(new Set(shapeMarkups).size).toBe(8);
});

test("a face from the id keeps its shape and colour and rests on a calm expression", () => {
  // Shape and colour of bots that store nothing must not move between releases.
  expect(resolveBotAvatar("rex", null)).toMatchObject({
    shape: "circle",
    color: { id: "pink" },
  });
  expect(resolveBotAvatar("reviewer", null)).toMatchObject({
    shape: "squircle",
    color: { id: "red" },
  });

  const calm = new Set([
    "neutral",
    "attentive",
    "happy",
    "curious",
    "proud",
    "shy",
  ]);
  const picked = new Set(
    Array.from(
      { length: 200 },
      (_, i) => resolveBotAvatar(`bot-${i}`, null).expression,
    ),
  );
  expect([...picked].every((e) => calm.has(e))).toBe(true);
  expect(picked.size).toBe(6);

  // A stored choice still wins, calm or not.
  expect(
    resolveBotAvatar("rex", {
      shape: "cloud",
      expression: "angry",
      color: "grey",
    }).expression,
  ).toBe("angry");
});

test("small avatars are flat, larger ones are lit, and every size moves", () => {
  const at = (size: number) =>
    renderToStaticMarkup(<AgentAvatar id="scout" mood="blocked" size={size} />);
  expect(at(20)).not.toContain("<linearGradient");
  expect(at(21)).toContain("<linearGradient");
  expect(at(16)).not.toContain("data-still");
  expect(at(35)).toContain("data-small");
  expect(at(36)).not.toContain("data-small");
  // The status mark stays at every size.
  expect(at(16)).toContain('data-kind="blocked"');

  // Two avatars on one page must not share a gradient id.
  const page = renderToStaticMarkup(
    <>
      <AgentAvatar id="a" size={36} />
      <AgentAvatar id="b" size={36} />
    </>,
  );
  const ids = [...page.matchAll(/<linearGradient id="([^"]+)"/g)].map(
    (m) => m[1],
  );
  expect(ids.length).toBe(2);
  expect(new Set(ids).size).toBe(2);
});

test("Main is a bot like the rest, with a fixed happy blue circle", () => {
  for (const stored of [
    null,
    { shape: "cloud", expression: "angry", color: "red" },
  ]) {
    const main = resolveBotAvatar("main", stored);
    expect([main.shape, main.expression, main.color.id]).toEqual([
      "circle",
      "happy",
      "blue",
    ]);
  }
  const html = renderToStaticMarkup(
    <AgentAvatar id="main" mood="blocked" size={56} />,
  );
  expect(html).toContain('class="bot-avatar"');
  expect(html).toContain('data-shape="circle"');
  expect(html).toContain('data-expression="happy"');
  expect(html).toContain('data-color="blue"');
  expect(html).toContain('data-kind="blocked"');
});

test("an avatar with no mood passed shows its bot's live state from the agents list", () => {
  const client = new QueryClient();
  client.setQueryData(agentKeys.all, {
    items: [
      { id: "scout", name: "Scout", mood: "blocked" },
      { id: "main", name: "Main", mood: "collaborating" },
    ],
  });
  const html = (node: ReactNode) =>
    renderToStaticMarkup(
      <QueryClientProvider client={client}>{node}</QueryClientProvider>,
    );
  expect(html(<AgentAvatar id="scout" size={18} />)).toContain(
    'data-state="blocked"',
  );
  expect(html(<AgentAvatar id="main" size={20} />)).toContain(
    'data-state="orbit"',
  );
  // A mood the caller passes wins over the list.
  expect(html(<AgentAvatar id="scout" mood="idle" size={18} />)).toContain(
    'data-state="idle"',
  );
  // An unknown bot stays idle.
  expect(html(<AgentAvatar id="ghost" size={18} />)).toContain(
    'data-state="idle"',
  );
});

test("the face acts out what a working bot is doing", () => {
  const state = (activity: AgentActivity) =>
    deriveBotVisualState({ mood: "focused", activity });
  expect(state("reading")).toBe("reading");
  expect(state("writing")).toBe("writing");
  expect(state("running")).toBe("running");
  expect(state("talking")).toBe("orbit");
  expect(state("thinking")).toBe("thinking");
  // Blocked and waiting for approval win over any activity.
  expect(deriveBotVisualState({ mood: "blocked", activity: "running" })).toBe(
    "blocked",
  );
  expect(
    deriveBotVisualState({ activity: "writing", pendingApprovalCount: 1 }),
  ).toBe("notification");
  // A new activity wins over a result still on show.
  expect(
    deriveBotVisualState({ activity: "reading", outcome: "success" }),
  ).toBe("reading");

  const running = renderToStaticMarkup(
    <AgentAvatar id="scout" mood="focused" activity="running" size={36} />,
  );
  expect(running).toContain('data-state="running"');
  expect(running).toContain('data-kind="running"');
});

test("a result shows for 5 seconds after the screen first sees it, then the face rests", () => {
  const now = Date.parse("2026-11-29T10:00:00Z");
  const at = (secondsAgo: number) =>
    new Date(now - secondsAgo * 1000).toISOString();
  // Fresh: on show until 5 s after it is first seen.
  expect(outcomeShownUntil(at(2), now)).toBe(now + 5000);
  // Seen late, within a minute, still plays for 5 s from now.
  expect(outcomeShownUntil(at(40), now)).toBe(now + 5000);
  // Older than a minute when first seen: not replayed.
  expect(outcomeShownUntil(at(61), now)).toBe(0);
  expect(outcomeShownUntil(undefined, now)).toBe(0);

  const fresh = new Date().toISOString();
  const done = renderToStaticMarkup(
    <AgentAvatar
      id="scout"
      mood="idle"
      lastOutcome="success"
      lastOutcomeAt={fresh}
      size={36}
    />,
  );
  expect(done).toContain('data-state="done"');
  const failed = renderToStaticMarkup(
    <AgentAvatar
      id="scout"
      mood="idle"
      lastOutcome="failed"
      lastOutcomeAt={fresh}
      size={36}
    />,
  );
  expect(failed).toContain('data-state="failed"');
  expect(failed).toContain('data-kind="failed"');
  const stale = renderToStaticMarkup(
    <AgentAvatar
      id="scout"
      mood="idle"
      lastOutcome="failed"
      lastOutcomeAt="2026-01-01T00:00:00Z"
      size={36}
    />,
  );
  expect(stale).toContain('data-state="idle"');
});
