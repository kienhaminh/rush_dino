import { useEffect, useState, useSyncExternalStore } from "react";
import {
  onlineManager,
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";
import {
  chatApi,
  chatKeys,
  type Conversation,
  type DisplayMessage,
  type Run,
} from "../api";
import { ApiError } from "@/lib/http";
import { settingsApi, settingsKeys } from "../../settings/api";
import { isLoopbackHost } from "@/lib/connectionState";
import { watchConversationChanges } from "@/lib/conversationEvents";

type SyncedConversation = Conversation & {
  cursor: string;
  snapshotCursor: string;
  olderCursor: string | null;
  displayMessages: DisplayMessage[];
};

const historyChanges = new WeakMap<QueryClient, Set<string>>();

function mergeMessages(
  previous: DisplayMessage[],
  incoming: DisplayMessage[],
  removed: string[] = [],
) {
  const messages = new Map(previous.map((item) => [item.message.id, item]));
  for (const id of removed) messages.delete(id);
  for (const item of incoming) messages.set(item.message.id, item);
  const displayMessages = [...messages.values()].sort((a, b) => {
    const x = a.order,
      y = b.order;
    if (x.createdAtText !== y.createdAtText)
      return x.createdAtText < y.createdAtText ? -1 : 1;
    if (x.stream !== y.stream) return x.stream - y.stream;
    const position = BigInt(x.position),
      other = BigInt(y.position);
    return position < other ? -1 : position > other ? 1 : 0;
  });
  return {
    displayMessages,
    messages: displayMessages.map((item) => item.message),
  };
}

export function useChat() {
  const client = useQueryClient();
  const online = useSyncExternalStore(
    (notify) => onlineManager.subscribe(notify),
    () => onlineManager.isOnline(),
  );
  const [eventsConnected, setEventsConnected] = useState(false);
  const conversation = useQuery({
    queryKey: chatKeys.conversation,
    queryFn: async ({ signal }): Promise<SyncedConversation> => {
      const previous = client.getQueryData<SyncedConversation>(
        chatKeys.conversation,
      );
      const update = await chatApi
        .updates(previous?.cursor, signal)
        .catch((error) => {
          if (error instanceof ApiError && error.status === 409)
            return chatApi.updates(undefined, signal);
          throw error;
        });
      const current = client.getQueryData<SyncedConversation>(
        chatKeys.conversation,
      )!;
      if (
        previous &&
        current &&
        previous.snapshotCursor !== current.snapshotCursor
      )
        return current;
      if (update.kind === "snapshot")
        return {
          id: "desktop",
          ...update.state,
          ...mergeMessages([], update.messages),
          cursor: update.cursor,
          snapshotCursor: update.cursor,
          olderCursor: update.olderCursor,
        };
      for (const id of update.removedMessageIds)
        historyChanges.get(client)?.add(id);
      for (const item of update.upserts)
        historyChanges.get(client)?.add(item.message.id);
      if (update.runUpserts.length || update.removedRunIds.length) {
        client.setQueryData<{ items: Run[] }>(chatKeys.runs, (cached) => {
          const runs = new Map(cached?.items.map((run) => [run.id, run]));
          for (const id of update.removedRunIds) runs.delete(id);
          for (const run of update.runUpserts)
            if (run.kind === "assistant" || runs.has(run.id))
              runs.set(run.id, run);
          return {
            items: [...runs.values()]
              .sort((a, b) =>
                (a.createdAt ?? "") < (b.createdAt ?? "") ? 1 : -1,
              )
              .slice(0, 1),
          };
        });
      }
      return {
        ...current,
        ...update.state,
        ...(update.upserts.length || update.removedMessageIds.length
          ? mergeMessages(
              current.displayMessages,
              update.upserts,
              update.removedMessageIds,
            )
          : {}),
        cursor: update.cursor,
      };
    },
    refetchInterval: (query) =>
      eventsConnected && !query.state.error
        ? false
        : query.state.data?.activeRun
          ? 1000
          : 3000,
    refetchIntervalInBackground: false,
  });
  const hasConversation = !!conversation.data;
  const transportOnline = online || isLoopbackHost();
  useEffect(() => {
    const controller = new AbortController();
    if (transportOnline && hasConversation)
      void watchConversationChanges(
        controller.signal,
        () =>
          void client.invalidateQueries({ queryKey: chatKeys.conversation }),
        (connected) => {
          if (!controller.signal.aborted) setEventsConnected(connected);
        },
      );
    return () => {
      controller.abort();
      setEventsConnected(false);
    };
  }, [client, transportOnline, hasConversation]);
  const history = useMutation({
    mutationFn: async () => {
      const previous = client.getQueryData<SyncedConversation>(
        chatKeys.conversation,
      );
      if (!previous?.olderCursor || historyChanges.has(client)) return;
      const changed = new Set<string>();
      historyChanges.set(client, changed);
      try {
        const page = await chatApi.history(previous.olderCursor);
        client.setQueryData<SyncedConversation>(
          chatKeys.conversation,
          (current) => {
            if (
              !current ||
              current.snapshotCursor !== previous.snapshotCursor ||
              current.olderCursor !== previous.olderCursor
            )
              return current;
            // A page may predate live changes. Live upserts and removals win.
            return {
              ...current,
              ...mergeMessages(
                page.messages.filter((item) => !changed.has(item.message.id)),
                current.displayMessages,
              ),
              olderCursor: page.olderCursor,
            };
          },
        );
      } catch (error) {
        if (error instanceof ApiError && error.status === 409) {
          // Only a fresh snapshot may replace an expired history boundary.
          const snapshot = await chatApi.updates();
          if (snapshot.kind === "snapshot")
            client.setQueryData<SyncedConversation>(
              chatKeys.conversation,
              (current) =>
                current?.snapshotCursor !== previous.snapshotCursor
                  ? current
                  : {
                      id: "desktop",
                      ...snapshot.state,
                      ...mergeMessages([], snapshot.messages),
                      cursor: snapshot.cursor,
                      snapshotCursor: snapshot.cursor,
                      olderCursor: snapshot.olderCursor,
                    },
            );
        } else throw error;
      } finally {
        historyChanges.delete(client);
      }
    },
    retry: false,
  });
  const profiles = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
    refetchInterval: 30_000,
    refetchIntervalInBackground: false,
  });
  const config = useQuery({
    queryKey: settingsKeys.config,
    queryFn: ({ signal }) => settingsApi.config(signal),
    refetchInterval: 30_000,
    refetchIntervalInBackground: false,
  });
  const runs = useQuery({
    queryKey: chatKeys.runs,
    queryFn: ({ signal }) => chatApi.runs(signal),
    refetchInterval: (query) =>
      eventsConnected && !query.state.error ? 15_000 : 3000,
    refetchIntervalInBackground: false,
  });
  const refresh = async () => {
    await Promise.all([
      client.invalidateQueries({ queryKey: chatKeys.conversation }),
      client.invalidateQueries({ queryKey: chatKeys.runs }),
    ]);
  };
  const submit = useMutation({
    mutationFn: chatApi.submit,
    retry: false,
    onSuccess: refresh,
  });
  return {
    online,
    conversation,
    history,
    profiles,
    config,
    runs,
    submit,
  };
}
