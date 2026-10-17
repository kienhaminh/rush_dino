import { providerConnectionSignature } from "./api";
import type {
  ProviderConnectionCheck,
  ProviderProfile,
  ProviderVerification,
} from "./api";

const storageKey = (id: string) =>
  `rushdino.provider-connection.v1.${encodeURIComponent(id)}`;

async function fingerprint(profile: ProviderProfile) {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(providerConnectionSignature(profile)),
  );
  return Array.from(new Uint8Array(digest), (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
}

export async function readProviderConnectionCheck(
  profile: ProviderProfile,
): Promise<ProviderConnectionCheck | null> {
  try {
    const raw = localStorage.getItem(storageKey(profile.id));
    if (!raw) return null;
    const saved: unknown = JSON.parse(raw);
    if (
      !saved ||
      typeof saved !== "object" ||
      !("fingerprint" in saved) ||
      !("connected" in saved) ||
      typeof saved.connected !== "boolean" ||
      !("checkedAt" in saved) ||
      typeof saved.checkedAt !== "number" ||
      !Number.isFinite(saved.checkedAt) ||
      saved.checkedAt <= 0 ||
      saved.fingerprint !== (await fingerprint(profile))
    ) {
      return null;
    }
    return {
      ok: saved.connected,
      remoteVerified: saved.connected,
      verification: saved.connected ? "verified" : "failed",
      message: "",
      checkedAt: saved.checkedAt,
      signature: providerConnectionSignature(profile),
    };
  } catch {
    return null;
  }
}

export function clearProviderConnectionCheck(id: string) {
  try {
    localStorage.removeItem(storageKey(id));
  } catch {
    // Browsers may disable storage; the in-memory status still works.
  }
}

export async function saveProviderConnectionCheck(
  profile: ProviderProfile,
  result: ProviderVerification,
): Promise<ProviderConnectionCheck> {
  const check = {
    ...result,
    signature: providerConnectionSignature(profile),
    checkedAt: Date.now(),
  };
  try {
    // Persist only status metadata; URLs and credentials never enter storage.
    localStorage.setItem(
      storageKey(profile.id),
      JSON.stringify({
        fingerprint: await fingerprint(profile),
        connected:
          result.ok &&
          result.remoteVerified &&
          result.verification === "verified",
        checkedAt: check.checkedAt,
      }),
    );
  } catch {
    clearProviderConnectionCheck(profile.id);
  }
  return check;
}
