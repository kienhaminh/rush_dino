import { useCallback, useEffect, useRef, useState } from "react";
import type { RefObject } from "react";
import type { Message } from "../chat/api";
import { hostActions } from "./actionHost";
import { studiosApi } from "./api";
import type {
  StudioActionCall,
  StudioDetail,
  StudioPermissions,
  StudioSession,
} from "./api";
import {
  BridgeDocument,
  event,
  permissionFor,
  reply,
  storageKeyProblem,
  type BridgeRequest,
} from "./bridge";

const RELOADED = "The Studio reloaded before it answered.";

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

function failCalls(studioId: string, conversationId: string, ids: string[]) {
  for (const callId of ids)
    void studiosApi
      .resolveAction(studioId, conversationId, callId, {
        ok: false,
        error: RELOADED,
      })
      .catch(() => {});
}

/**
 * Hosts the bridge for one mounted Studio frame: validates the frame's
 * requests, relays them to the server with the frame's revision, delivers
 * agent action calls and forwards the session's new agent messages. The
 * frame is keyed by revision and session, so each document belongs to one
 * session; `BridgeDocument` tracks which document is current.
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
  const [frameDoc] = useState(() => new BridgeDocument<StudioActionCall>());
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
      if (frameDoc.offer(call))
        post(
          event("action", frameDoc.doc ?? "", {
            callId: call.id,
            name: call.name,
            input: call.input,
          }),
        );
    },
    [frameDoc, post],
  );

  useEffect(() => {
    seenMessages.current = null;
    return () => {
      // Late answers from this session's document must not reach the next.
      const lost = [...frameDoc.reset(), ...frameDoc.clearQueue()];
      if (conversationId) failCalls(studio.id, conversationId, lost);
    };
  }, [conversationId, frameDoc, revision, studio.id]);

  const handle = useCallback(
    async (request: BridgeRequest): Promise<unknown> => {
      const needed = permissionFor(request.method);
      if (needed && !permissions[needed])
        throw new Error(`This Studio has no ${needed} permission.`);
      if ("key" in request.params) {
        const problem = storageKeyProblem(request.params.key);
        if (problem) throw new Error(problem);
      }
      switch (request.method) {
        case "bridge.ready":
          for (const call of frameDoc.open()) deliver(call);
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
        case "actions.result": {
          const { callId, ok, result, error } = request.params;
          if (!conversationId || !frameDoc.answer(callId))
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
      frameDoc,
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
      const accepted = frameDoc.accept(message.data);
      if (!accepted) return;
      const { request, lost } = accepted;
      if (conversationId) failCalls(studio.id, conversationId, lost);
      if (request.method === "bridge.closing") return;
      const generation = frameDoc.generation;
      const finish = (outcome: Parameters<typeof reply>[2]) => {
        if (frameDoc.isCurrent(generation))
          post(reply(request.id, request.doc, outcome));
      };
      handle(request).then(
        (result) => finish({ ok: true, result }),
        (error: unknown) => {
          const text = error instanceof Error ? error.message : String(error);
          setActivity((current) => ({ ...current, error: text }));
          finish({ ok: false, error: text });
        },
      );
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [conversationId, frameDoc, frame, handle, post, studio.id]);

  useEffect(() => {
    if (!conversationId) return;
    // Agents waiting on this page learn at once that it is gone.
    return hostActions({
      studioId: studio.id,
      conversationId,
      deliver,
      api: studiosApi,
    });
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
        frameDoc.ready &&
        message.role === "assistant" &&
        message.content.trim()
      )
        post(
          event("agent.message", frameDoc.doc ?? "", {
            id: message.id,
            role: message.role,
            content: message.content,
            createdAt: message.created_at,
          }),
        );
    }
  }, [frameDoc, messages, permissions.agent, post]);

  return activity;
}
