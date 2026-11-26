import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { AgentAvatar } from "./AgentAvatar";
import {
  BOT_AVATAR_COLORS,
  BOT_AVATAR_EXPRESSIONS,
  BOT_AVATAR_SHAPES,
  deriveBotVisualState,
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
  expect(
    deriveBotVisualState({
      mood: "idle",
      lastCompletedAt: new Date().toISOString(),
    }),
  ).toBe("done");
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
