import type { ProviderProfile } from "../api";

const SIGN_IN_HOSTS: Record<string, string> = {
  openai: "auth.openai.com",
  anthropic: "claude.ai",
};

export function canSignIn(
  profile: Pick<ProviderProfile, "provider_kind" | "auth_method">,
) {
  return (
    profile.auth_method === "oauth" && profile.provider_kind in SIGN_IN_HOSTS
  );
}

/** Rows the server derives from a top-level API key; deleting them removes nothing. */
export function isLegacyProfile(profile: Pick<ProviderProfile, "id">) {
  return profile.id === "openai" || profile.id === "anthropic";
}

/** The sign-in page to open, or null unless it is the provider's own HTTPS authorize page. */
export function signInUrl(kind: string, value: string): string | null {
  const host = SIGN_IN_HOSTS[kind];
  if (!host) return null;
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    return null;
  }
  const valid =
    url.protocol === "https:" &&
    url.hostname === host &&
    url.port === "" &&
    url.username === "" &&
    url.password === "" &&
    url.pathname === "/oauth/authorize" &&
    url.hash === "";
  return valid ? url.href : null;
}
