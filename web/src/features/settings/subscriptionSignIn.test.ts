import { describe, expect, test } from "bun:test";
import { canSignIn, isLegacyProfile, signInUrl } from "./subscriptionSignIn";

describe("signInUrl", () => {
  test("accepts each provider's own authorize page", () => {
    expect(
      signInUrl("openai", "https://auth.openai.com/oauth/authorize?x=1"),
    ).toBe("https://auth.openai.com/oauth/authorize?x=1");
    expect(
      signInUrl("anthropic", "https://claude.ai/oauth/authorize?x=1"),
    ).toBe("https://claude.ai/oauth/authorize?x=1");
  });

  test("refuses another provider's host, a non-HTTPS URL or another path", () => {
    expect(signInUrl("openai", "https://claude.ai/oauth/authorize")).toBeNull();
    expect(
      signInUrl("openai", "http://auth.openai.com/oauth/authorize"),
    ).toBeNull();
    expect(signInUrl("anthropic", "https://claude.ai/login")).toBeNull();
    expect(
      signInUrl("anthropic", "https://user@claude.ai/oauth/authorize"),
    ).toBeNull();
    expect(signInUrl("openai", "not a url")).toBeNull();
    expect(
      signInUrl("openrouter", "https://auth.openai.com/oauth/authorize"),
    ).toBeNull();
  });
});

describe("canSignIn", () => {
  test("only OAuth profiles of providers with a sign-in flow", () => {
    expect(canSignIn({ provider_kind: "openai", auth_method: "oauth" })).toBe(
      true,
    );
    expect(
      canSignIn({ provider_kind: "anthropic", auth_method: "oauth" }),
    ).toBe(true);
    expect(canSignIn({ provider_kind: "openai", auth_method: "apikey" })).toBe(
      false,
    );
    expect(
      canSignIn({ provider_kind: "openrouter", auth_method: "oauth" }),
    ).toBe(false);
  });
});

describe("isLegacyProfile", () => {
  test("marks the rows the server derives from top-level keys", () => {
    expect(isLegacyProfile({ id: "openai" })).toBe(true);
    expect(isLegacyProfile({ id: "anthropic" })).toBe(true);
    expect(
      isLegacyProfile({ id: "9f417ce0-3f23-4ffc-b1db-62ccd9e671a0" }),
    ).toBe(false);
  });
});
