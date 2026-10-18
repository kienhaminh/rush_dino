import { useCallback, useEffect, useRef, useState } from "react";
import type { RefObject } from "react";
import type { Message } from "../chat/api";
import { studiosApi } from "./api";
import type {
  StudioActionCall,
  StudioDetail,
  StudioPermissions,
  StudioSession,
} from "./api";
import {
  event,
  missingPermission,
  parseBridgeRequest,
  projectFilePathProblem,
  reply,
  storageKeyProblem,
  type BridgeRequest,
} from "./bridge";

const ACTION_POLL_MS = 1000;

type Options = {
  frame: RefObject<HTMLIFrameElement | null>;
  studio: StudioDetail;
  revision: number;
  permissions: StudioPermissions;
  session: StudioSession | null;
  messages: Message[] | undefined;
};

export type BridgeActivity = { actions: number; error: string };

/** Posts to the frame's current window, which changes when it reloads. */
function postTo(frame: RefObject<HTMLIFrameElement | null>, message: unknown) {
  frame.current?.contentWindow?.postMessage(message, "*");
}

/**
 * Hosts the bridge for one mounted Studio frame: validates the frame's
 * requests, relays them to the server with the frame's revision, delivers
 * agent action calls and forwards the session's new agent messages.
 */
export function useStudioBridge({
  frame,
  studio,
  revision,
  permissions,
  session,
  messages,
}: Options): BridgeActivity {
  const conversationId = session?.conversationId ?? null;
  const lastId = useRef(0);
  const ready = useRef(false);
  const queued = useRef<StudioActionCall[]>([]);
  const inFlight = useRef(new Set<string>());
  const seenMessages = useRef<Set<string> | null>(null);
  const [activity, setActivity] = useState<BridgeActivity>({
    actions: 0,
    error: "",
  });

  const post = useCallback(
    (message: unknown) => postTo(frame, message),
    [frame],
  );

  const deliver = useCallback(
    (call: StudioActionCall) => {
      inFlight.current.add(call.id);
      post(
        event("action", {
          callId: call.id,
          name: call.name,
          input: call.input,
        }),
      );
    },
    [post],
  );

  useEffect(() => {
    lastId.current = 0;
    ready.current = false;
    queued.current = [];
    seenMessages.current = null;
    const pending = inFlight.current;
    return () => {
      // A reloaded frame never answers; tell the waiting agent now.
      if (conversationId)
        for (const callId of pending)
          void studiosApi
            .resolveAction(studio.id, conversationId, callId, {
              ok: false,
              error: "The Studio reloaded before it answered.",
            })
            .catch(() => {});
      pending.clear();
    };
  }, [conversationId, revision, studio.id]);

  const handle = useCallback(
    async (request: BridgeRequest): Promise<unknown> => {
      const needed = missingPermission(request.method, permissions);
      if (needed) throw new Error(`This Studio has no ${needed} permission.`);
      if ("key" in request.params) {
        const problem = storageKeyProblem(request.params.key);
        if (problem) throw new Error(problem);
      }
      if ("path" in request.params) {
        const problem = projectFilePathProblem(request.params.path);
        if (problem) throw new Error(problem);
      }
      if (request.method.startsWith("files.") && !session?.projectId)
        throw new Error(
          "This Studio session has no Project; choose one to use its files.",
        );
      switch (request.method) {
        case "bridge.ready":
          ready.current = true;
          for (const call of queued.current.splice(0)) deliver(call);
          return {
            studio: studio.id,
            revision,
            permissions,
            actions: (studio.actions ?? []).map((action) => action.name),
            projectId: session?.projectId ?? null,
          };
        case "storage.get":
          return (
            await studiosApi.storageGet(studio.id, revision, request.params.key)
          ).value;
        case "storage.set":
          await studiosApi.storageSet(
            studio.id,
            revision,
            request.params.key,
            request.params.value,
          );
          return null;
        case "storage.list":
          return (await studiosApi.storageList(studio.id, revision)).entries;
        case "state.publish":
          if (!conversationId)
            throw new Error("The Studio session is not open yet.");
          await studiosApi.publishState(
            studio.id,
            conversationId,
            revision,
            request.params.summary,
          );
          return null;
        case "agent.send": {
          if (!conversationId)
            throw new Error("The Studio session is not open yet.");
          const run = await studiosApi.send(studio.id, conversationId, {
            message: request.params.text,
            fromApp: true,
            revision,
          });
          return { runId: run.id };
        }
        case "files.list":
          if (!conversationId)
            throw new Error("The Studio session is not open yet.");
          return await studiosApi.projectFilesList(
            studio.id,
            conversationId,
            revision,
          );
        case "files.read":
          if (!conversationId)
            throw new Error("The Studio session is not open yet.");
          return await studiosApi.projectFileRead(
            studio.id,
            conversationId,
            revision,
            request.params.path,
          );
        case "files.write":
          if (!conversationId)
            throw new Error("The Studio session is not open yet.");
          return await studiosApi.projectFileWrite(
            studio.id,
            conversationId,
            revision,
            request.params.path,
            request.params.content,
            request.params.baseDigest,
          );
        case "actions.result": {
          const { callId, ok, result, error } = request.params;
          if (!conversationId || !inFlight.current.delete(callId))
            throw new Error(`No action call ${callId} is waiting.`);
          await studiosApi.resolveAction(
            studio.id,
            conversationId,
            callId,
            ok ? { ok, result } : { ok, error },
          );
          setActivity((current) => ({
            ...current,
            actions: current.actions + 1,
          }));
          return null;
        }
      }
    },
    [
      conversationId,
      deliver,
      permissions,
      revision,
      session?.projectId,
      studio,
    ],
  );

  useEffect(() => {
    const onMessage = (message: MessageEvent<unknown>) => {
      if (
        message.source !== frame.current?.contentWindow ||
        message.origin !== "null"
      )
        return;
      const request = parseBridgeRequest(message.data, lastId.current);
      if (!request) return;
      lastId.current = request.id;
      if ("refused" in request) {
        setActivity((current) => ({ ...current, error: request.refused }));
        post(reply(request.id, { ok: false, error: request.refused }));
        return;
      }
      handle(request).then(
        (result) => post(reply(request.id, { ok: true, result })),
        (error: unknown) => {
          const text = error instanceof Error ? error.message : String(error);
          setActivity((current) => ({ ...current, error: text }));
          post(reply(request.id, { ok: false, error: text }));
        },
      );
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [frame, handle, post]);

  useEffect(() => {
    if (!conversationId) return;
    const controller = new AbortController();
    let timer = 0;
    const poll = async () => {
      try {
        const { calls } = await studiosApi.pendingActions(
          studio.id,
          conversationId,
          controller.signal,
        );
        for (const call of calls)
          if (ready.current) deliver(call);
          else queued.current.push(call);
      } catch {
        // The next poll retries; the server times out unanswered calls.
      }
      if (!controller.signal.aborted)
        timer = window.setTimeout(poll, ACTION_POLL_MS);
    };
    void poll();
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [conversationId, deliver, studio.id]);

  useEffect(() => {
    if (!messages) return;
    if (!seenMessages.current) {
      seenMessages.current = new Set(messages.map((message) => message.id));
      return;
    }
    for (const message of messages) {
      if (seenMessages.current.has(message.id)) continue;
      seenMessages.current.add(message.id);
      if (
        permissions.agent &&
        ready.current &&
        message.role === "assistant" &&
        message.content.trim()
      )
        post(
          event("agent.message", {
            id: message.id,
            role: message.role,
            content: message.content,
            createdAt: message.created_at,
          }),
        );
    }
  }, [messages, permissions.agent, post]);

  return activity;
}
