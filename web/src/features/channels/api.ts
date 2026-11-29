import { request, segment } from "@/lib/http";

export type ChannelState = "pending" | "active" | "paused" | "blocked";
export type SeatRole = "lead" | "member" | "observer";
export type ParticipantRole = "staff" | "customer" | "blocked";

export type ChannelSeat = {
  botId: string;
  botName: string;
  role: SeatRole;
  accountUsername?: string | null;
};

export type Channel = {
  id: string;
  platform: string;
  externalChatId: string;
  externalThreadId: string;
  kind: "dm" | "group" | "topic";
  title: string;
  state: ChannelState;
  notes: string;
  conversationId: string;
  createdAt: string;
  updatedAt: string;
  seats: ChannelSeat[];
  lastMessageAt?: string | null;
  messageCount: number;
};

export type ChannelMessage = {
  id: string;
  direction: "in" | "out";
  senderUserId?: string | null;
  senderName?: string | null;
  senderRole?: "operator" | ParticipantRole | null;
  botId?: string | null;
  text: string;
  state: string;
  error?: string | null;
  createdAt: string;
};

export const CHANNEL_STATES: { value: ChannelState; label: string }[] = [
  { value: "pending", label: "Pending" },
  { value: "active", label: "Active" },
  { value: "paused", label: "Paused" },
  { value: "blocked", label: "Blocked" },
];

export const SEAT_ROLES: { value: SeatRole; label: string }[] = [
  { value: "lead", label: "Lead" },
  { value: "member", label: "Member" },
  { value: "observer", label: "Observer" },
];

export const PARTICIPANT_ROLES: { value: ParticipantRole; label: string }[] = [
  { value: "customer", label: "Customer" },
  { value: "staff", label: "Staff" },
  { value: "blocked", label: "Blocked" },
];

export const channelKeys = {
  all: ["channels"] as const,
  messages: (id: string) => ["channels", id, "messages"] as const,
};

export const channelsApi = {
  list: (signal?: AbortSignal) =>
    request<Channel[]>("/api/channels", { signal }),
  update: (id: string, body: { state?: ChannelState; notes?: string }) =>
    request<Channel>(`/api/channels/${segment(id)}`, { method: "PATCH", body }),
  setSeat: (id: string, botId: string, role: SeatRole) =>
    request<Channel>(`/api/channels/${segment(id)}/seats/${segment(botId)}`, {
      method: "PUT",
      body: { role },
    }),
  messages: (id: string, signal?: AbortSignal) =>
    request<ChannelMessage[]>(`/api/channels/${segment(id)}/messages`, {
      signal,
    }),
  setParticipant: (platform: string, userId: string, role: ParticipantRole) =>
    request<unknown>(
      `/api/channel-participants/${segment(platform)}/${segment(userId)}`,
      { method: "PUT", body: { role } },
    ),
};
