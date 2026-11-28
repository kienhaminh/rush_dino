import { useSyncExternalStore } from "react";
import { ApiError, messageOf } from "@/lib/http";
import type { Run } from "../api";
import type { OutgoingMessage } from "./outgoingMessage";

const key = "rushdino-web-pending-send-v1";
type PendingSend = OutgoingMessage & {
  id: string;
  state: "sending" | "admitted" | "failed" | "unconfirmed";
  error?: string;
  run?: Run;
};
let cachedRaw: string | null | undefined;
let cached: PendingSend | null = null;
let memoryOnly = false;
const listeners = new Set<() => void>();

function read(): PendingSend | null {
  if (memoryOnly) return cached;
  try {
    const raw = sessionStorage.getItem(key);
    if (raw === cachedRaw) return cached;
    cachedRaw = raw;
    cached = null;
    if (raw) {
      const value = JSON.parse(raw);
      if (
        value &&
        typeof value.id === "string" &&
        typeof value.createdAt === "string" &&
        typeof value.body?.message === "string" &&
        Array.isArray(value.body?.skillNames) &&
        value.body.skillNames.every(
          (skill: unknown) => typeof skill === "string",
        ) &&
        (value.body.steering === undefined ||
          (value.body.steering &&
            typeof value.body.steering.runId === "string" &&
            typeof value.body.steering.requestId === "string")) &&
        Array.isArray(value.previousIds) &&
        value.previousIds.every((id: unknown) => typeof id === "string") &&
        (value.error === undefined || typeof value.error === "string") &&
        (value.run === undefined ||
          (value.run &&
            typeof value.run.id === "string" &&
            typeof value.run.state === "string" &&
            (value.run.traceId == null ||
              typeof value.run.traceId === "string") &&
            (value.run.error == null ||
              typeof value.run.error === "string"))) &&
        ["sending", "admitted", "failed", "unconfirmed"].includes(value.state)
      ) {
        cached = {
          ...value,
          previousIds: new Set(value.previousIds),
          state:
            value.state === "sending" || value.state === "admitted"
              ? "unconfirmed"
              : value.state,
        };
      }
    }
  } catch {
    /* Keep the in-memory send when storage is unavailable. */
  }
  return cached;
}

export function savePendingSend(value: PendingSend | null) {
  cached = value;
  cachedRaw = value
    ? JSON.stringify({ ...value, previousIds: [...value.previousIds] })
    : null;
  try {
    if (cachedRaw) sessionStorage.setItem(key, cachedRaw);
    else sessionStorage.removeItem(key);
    memoryOnly = false;
  } catch {
    memoryOnly = true;
  }
  listeners.forEach((notify) => notify());
}

export function beginPendingSend(outgoing: OutgoingMessage) {
  const pending: PendingSend = {
    ...outgoing,
    id: crypto.randomUUID(),
    state: "sending",
  };
  savePendingSend(pending);
  // This callback belongs to the submission, not the mounted page.
  return (result: { run: Run } | { error: unknown }) => {
    if (read()?.id !== pending.id) return;
    if ("run" in result)
      savePendingSend({ ...pending, state: "admitted", run: result.run });
    else {
      const rejected =
        result.error instanceof ApiError &&
        result.error.status >= 400 &&
        result.error.status < 500 &&
        result.error.status !== 408;
      savePendingSend({
        ...pending,
        state: rejected ? "failed" : "unconfirmed",
        error: messageOf(result.error),
      });
    }
  };
}

export function usePendingSend() {
  return useSyncExternalStore((notify) => {
    listeners.add(notify);
    return () => {
      listeners.delete(notify);
    };
  }, read);
}
