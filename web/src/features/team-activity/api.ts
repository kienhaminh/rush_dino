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
  kind?: string;
  mission_id?: string | null;
  loop_id?: string | null;
};

export type TeamActivityOptions = {
  limit?: number;
  date?: string;
  until?: string;
  tzOffsetMins?: number;
  kind?: string;
  missionId?: string;
};

export const teamActivityApi = {
  list: (
    agent: string,
    state: string,
    before: string | null,
    since: string | null,
    signal?: AbortSignal,
    options?: TeamActivityOptions,
  ) => {
    const query = new URLSearchParams({
      limit: String(options?.limit ?? 50),
    });
    if (agent) query.set("agent", agent);
    if (state) query.set("state", state);
    if (before) query.set("before", before);
    if (since) query.set("since", since);
    if (options?.until) query.set("until", options.until);
    if (options?.date) query.set("date", options.date);
    if (options?.tzOffsetMins !== undefined) {
      query.set("tzOffsetMins", String(options.tzOffsetMins));
    }
    if (options?.kind) query.set("kind", options.kind);
    if (options?.missionId) query.set("missionId", options.missionId);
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
