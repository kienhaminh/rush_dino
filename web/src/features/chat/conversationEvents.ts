import { sessionHeaders } from "../../lib/browserSession";
import { segment } from "../../lib/http";

/** Notifications only wake the durable delta reader; they never advance its cursor. */
export async function watchConversationChanges(
  signal: AbortSignal,
  changed: () => void,
  connection: (connected: boolean) => void,
  conversationId = "desktop",
) {
  const path = `/api/conversations/${segment(conversationId)}/events`;
  let delay = 1000;
  while (!signal.aborted) {
    const started = Date.now();
    try {
      const response = await fetch(path, {
        signal,
        cache: "no-store",
        credentials: "omit",
        redirect: "error",
        headers: { ...sessionHeaders(path), Accept: "text/event-stream" },
      });
      if (
        !response.ok ||
        response.headers.get("content-type")?.split(";")[0]?.trim() !==
          "text/event-stream" ||
        !response.body
      ) {
        await response.body?.cancel();
        throw new Error("Conversation events unavailable");
      }
      connection(true);
      const reader = response.body.getReader();
      const cancel = () => void reader.cancel().catch(() => {});
      signal.addEventListener("abort", cancel, { once: true });
      try {
        const decoder = new TextDecoder();
        let buffer = "";
        let event = "";
        let data = false;
        let carriageReturn = false;
        while (!signal.aborted) {
          const chunk = await reader.read();
          if (chunk.done) break;
          // SSE permits CR, LF and CRLF, even when a delimiter spans chunks.
          for (const char of decoder.decode(chunk.value, { stream: true })) {
            if (char === "\n" && carriageReturn) {
              carriageReturn = false;
              continue;
            }
            carriageReturn = char === "\r";
            if (char !== "\r" && char !== "\n") {
              buffer += char;
              if (buffer.length > 4096)
                throw new Error("Conversation event exceeds its limit");
              continue;
            }
            if (buffer === "") {
              if (event === "changed" && data && !signal.aborted) changed();
              event = "";
              data = false;
            } else if (buffer.startsWith("event:")) {
              event = buffer.slice(6).replace(/^ /, "");
            } else if (buffer.startsWith("data:") || buffer === "data") {
              data = true;
            }
            buffer = "";
          }
        }
      } finally {
        signal.removeEventListener("abort", cancel);
        await reader.cancel().catch(() => {});
        reader.releaseLock();
      }
    } catch {
      // Delta polling remains available while the transport reconnects.
    } finally {
      connection(false);
    }
    if (signal.aborted) return;
    if (Date.now() - started >= 15000) delay = 1000;
    await new Promise<void>((resolve) => {
      const done = () => {
        clearTimeout(timer);
        signal.removeEventListener("abort", done);
        resolve();
      };
      const timer = setTimeout(done, delay);
      signal.addEventListener("abort", done, { once: true });
      if (signal.aborted) done();
    });
    delay = Math.min(delay * 2, 30000);
  }
}
