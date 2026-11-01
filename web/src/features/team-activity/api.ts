import { request, segment } from "../../lib/http";

export type MessageState = "pending" | "processing" | "processed" | "failed";
export type TeamMessage = {
  id: string;
  from_agent: string;
  to_agent: string;
  content: string;
  read: boolean;
  created_at: string;
  state: MessageState;
  reply_to_message_id: string | null;
  failure_reason: string | null;
};
export const teamActivityApi = {
  list: (
    agent: string,
    state: string,
    before: string | null,
    since: string | null,
    signal?: AbortSignal,
  ) => {
    const query = new URLSearchParams({ limit: "50" });
    if (agent) query.set("agent", agent);
    if (state) query.set("state", state);
    if (before) query.set("before", before);
    if (since) query.set("since", since);
    return request<{ items: TeamMessage[]; nextCursor: string | null }>(
      `/api/team-activity?${query}`,
      { signal },
    );
  },
  detail: (id: string, signal?: AbortSignal) =>
    request<{
      message: TeamMessage;
      replies: TeamMessage[];
      repliesTruncated: boolean;
    }>(`/api/team-activity/${segment(id)}`, { signal }),
};
