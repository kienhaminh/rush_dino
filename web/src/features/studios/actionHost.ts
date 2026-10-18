import type { StudioActionCall } from "./api";

export const ACTION_POLL_MS = 1000;

type Api = {
  pendingActions: (
    id: string,
    conversationId: string,
    host: string,
    signal: AbortSignal,
  ) => Promise<{ calls: StudioActionCall[] }>;
  closeActions: (
    id: string,
    conversationId: string,
    host: string,
    keepalive?: boolean,
  ) => Promise<void>;
};

type Page = Pick<
  Window,
  "addEventListener" | "removeEventListener" | "setTimeout" | "clearTimeout"
>;

/** A fresh id for one page's hold on a Studio session. */
export function newHostId(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
}

/**
 * Hosts a Studio session's action calls for this page: polls as its own host,
 * hands each call to `deliver`, and tells the server when the page lets go —
 * on `stop`, and with a keepalive request when the browser hides the page.
 * A page shown again polls under a new host id, so a late close for the old
 * one cannot end the new hold. Returns `stop`.
 */
export function hostActions({
  studioId,
  conversationId,
  deliver,
  api,
  onRelease = () => {},
  page = window,
  hostId = newHostId,
}: {
  studioId: string;
  conversationId: string;
  deliver: (call: StudioActionCall) => void;
  api: Api;
  /** Runs when this page lets go; the server fails what it held. */
  onRelease?: () => void;
  page?: Page;
  hostId?: () => string;
}): () => void {
  let held: { host: string; controller: AbortController } | null = null;
  let timer = 0;
  const start = () => {
    if (held) return;
    const current = { host: hostId(), controller: new AbortController() };
    held = current;
    const { signal } = current.controller;
    const poll = async () => {
      if (signal.aborted) return;
      try {
        const { calls } = await api.pendingActions(
          studioId,
          conversationId,
          current.host,
          signal,
        );
        if (!signal.aborted) for (const call of calls) deliver(call);
      } catch {
        // The next poll retries; the server times out unanswered calls.
      }
      if (!signal.aborted) timer = page.setTimeout(poll, ACTION_POLL_MS);
    };
    void poll();
  };
  const release = (keepalive: boolean) => {
    if (!held) return;
    const { host, controller } = held;
    held = null;
    controller.abort();
    page.clearTimeout(timer);
    onRelease();
    void api
      .closeActions(studioId, conversationId, host, keepalive)
      .catch(() => {});
  };
  const onHide = () => release(true);
  page.addEventListener("pagehide", onHide);
  page.addEventListener("pageshow", start);
  start();
  return () => {
    page.removeEventListener("pagehide", onHide);
    page.removeEventListener("pageshow", start);
    release(false);
  };
}
