import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AsyncContent, ErrorNotice } from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Textarea } from "@/components/ui/textarea";
import { FormSelect } from "@/features/agents/FormSelect";
import { attentionKeys } from "@/lib/attentionApi";
import {
  CHANNEL_STATES,
  PARTICIPANT_ROLES,
  SEAT_ROLES,
  channelKeys,
  channelsApi,
  type Channel,
  type ChannelMessage,
  type ChannelState,
  type ParticipantRole,
  type SeatRole,
} from "./api";

const KIND_LABEL: Record<Channel["kind"], string> = {
  dm: "Private chat",
  group: "Group",
  topic: "Topic",
};

const PLATFORM_LABEL: Record<string, string> = { telegram: "Telegram" };

function stateVariant(state: ChannelState) {
  switch (state) {
    case "active":
      return "positive" as const;
    case "pending":
      return "attention" as const;
    case "blocked":
      return "destructive" as const;
    default:
      return "outline" as const;
  }
}

function channelTitle(channel: Channel) {
  return channel.title.trim() || KIND_LABEL[channel.kind];
}

export function ChannelsPage() {
  const channelsQuery = useQuery({
    queryKey: channelKeys.all,
    queryFn: ({ signal }) => channelsApi.list(signal),
    refetchInterval: 5000,
  });
  const channels = channelsQuery.data ?? [];
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const selected =
    channels.find((channel) => channel.id === selectedId) ?? channels[0];

  return (
    <div
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      role="region"
      aria-label="Channels"
    >
      <h1 className="sr-only">Channels</h1>
      <AsyncContent
        pending={channelsQuery.isPending}
        error={channelsQuery.error}
        retry={channelsQuery.refetch}
      >
        {channels.length === 0 ? (
          <div className="px-5 py-8 text-sm text-muted-foreground max-md:px-4">
            <p className="font-medium text-foreground">No outside chats yet</p>
            <p className="mt-1 max-w-prose">
              Connect a bot to Telegram from its card on Home, then add the bot
              to a group or send it a message. New chats wait here until you
              review them.
            </p>
          </div>
        ) : (
          <div className="grid min-h-0 flex-1 grid-cols-[280px_minmax(0,1fr)] gap-4 px-5 pb-5 max-md:grid-cols-1 max-md:px-4">
            <ChannelList
              channels={channels}
              selectedId={selected?.id}
              onSelect={setSelectedId}
            />
            {selected ? (
              <ChannelDetail key={selected.id} channel={selected} />
            ) : null}
          </div>
        )}
      </AsyncContent>
    </div>
  );
}

function ChannelList({
  channels,
  selectedId,
  onSelect,
}: {
  channels: Channel[];
  selectedId?: string;
  onSelect: (id: string) => void;
}) {
  return (
    <ScrollArea className="min-h-0 max-md:max-h-64">
      <ul className="flex flex-col gap-1" aria-label="Channel list">
        {channels.map((channel) => (
          <li key={channel.id}>
            <button
              type="button"
              aria-current={channel.id === selectedId ? "true" : undefined}
              onClick={() => onSelect(channel.id)}
              className="flex w-full flex-col gap-0.5 rounded-md px-2.5 py-2 text-left text-sm hover:bg-muted aria-[current=true]:bg-muted"
            >
              <span className="flex min-w-0 items-center gap-2">
                <span className="min-w-0 flex-1 truncate font-medium">
                  {channelTitle(channel)}
                </span>
                <Badge variant={stateVariant(channel.state)}>
                  {channel.state}
                </Badge>
              </span>
              <span className="text-xs text-muted-foreground">
                {PLATFORM_LABEL[channel.platform] ?? channel.platform} ·{" "}
                {KIND_LABEL[channel.kind]} ·{" "}
                {channel.seats.map((seat) => seat.botName).join(", ") ||
                  "no bots"}
              </span>
            </button>
          </li>
        ))}
      </ul>
    </ScrollArea>
  );
}

function ChannelDetail({ channel }: { channel: Channel }) {
  const client = useQueryClient();
  const [notes, setNotes] = useState(channel.notes);
  const refresh = async () => {
    await Promise.all([
      client.invalidateQueries({ queryKey: channelKeys.all }),
      client.invalidateQueries({ queryKey: attentionKeys.all }),
    ]);
  };
  const update = useMutation({
    mutationFn: (body: { state?: ChannelState; notes?: string }) =>
      channelsApi.update(channel.id, body),
    onSuccess: refresh,
  });
  const seat = useMutation({
    mutationFn: ({ botId, role }: { botId: string; role: SeatRole }) =>
      channelsApi.setSeat(channel.id, botId, role),
    onSuccess: refresh,
  });
  const error = update.error ?? seat.error;

  return (
    <ScrollArea className="min-h-0">
      <section
        className="flex max-w-3xl flex-col gap-5 pb-2"
        aria-label={channelTitle(channel)}
      >
        <header className="flex flex-wrap items-start gap-3">
          <div className="min-w-0 flex-1">
            <h2 className="truncate text-base font-semibold">
              {channelTitle(channel)}
            </h2>
            <p className="text-xs text-muted-foreground">
              {PLATFORM_LABEL[channel.platform] ?? channel.platform} ·{" "}
              {KIND_LABEL[channel.kind]}
            </p>
          </div>
          <div className="w-36">
            <FormSelect
              id={`channel-state-${channel.id}`}
              options={CHANNEL_STATES}
              value={channel.state}
              onValueChange={(state) =>
                update.mutate({ state: state as ChannelState })
              }
            />
          </div>
        </header>

        {channel.state === "pending" ? (
          <p className="rounded-md bg-attention-surface px-3 py-2 text-sm text-attention">
            Nobody answers here yet. Set the channel to Active to let its lead
            bot reply, or Blocked to ignore it.
          </p>
        ) : null}
        {channel.platform === "telegram" && channel.kind !== "dm" ? (
          <p className="text-xs text-muted-foreground">
            In a Telegram group a bot sees every message only with privacy mode
            off in BotFather or as a group admin; otherwise it sees commands,
            mentions and replies to it.
          </p>
        ) : null}
        {error ? <ErrorNotice error={error} /> : null}

        <div className="flex flex-col gap-2">
          <h3 className="text-sm font-medium">Bots in this chat</h3>
          <ul className="flex flex-col gap-1.5">
            {channel.seats.map((entry) => (
              <li key={entry.botId} className="flex items-center gap-3 text-sm">
                <span className="min-w-0 flex-1 truncate">
                  {entry.botName}
                  {entry.accountUsername ? (
                    <span className="text-muted-foreground">
                      {" "}
                      @{entry.accountUsername}
                    </span>
                  ) : null}
                </span>
                <div className="w-32">
                  <FormSelect
                    id={`seat-${channel.id}-${entry.botId}`}
                    options={SEAT_ROLES}
                    value={entry.role}
                    onValueChange={(role) =>
                      seat.mutate({
                        botId: entry.botId,
                        role: role as SeatRole,
                      })
                    }
                  />
                </div>
              </li>
            ))}
          </ul>
        </div>

        <div className="flex flex-col gap-2">
          <label
            htmlFor={`notes-${channel.id}`}
            className="text-sm font-medium"
          >
            Notes for the bots
          </label>
          <Textarea
            id={`notes-${channel.id}`}
            value={notes}
            maxLength={4000}
            placeholder="For example: reply in English, keep it short, never quote prices."
            onChange={(event) => setNotes(event.target.value)}
          />
          <div>
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={notes === channel.notes || update.isPending}
              onClick={() => update.mutate({ notes })}
            >
              Save notes
            </Button>
          </div>
        </div>

        <Transcript channel={channel} />
      </section>
    </ScrollArea>
  );
}

function Transcript({ channel }: { channel: Channel }) {
  const client = useQueryClient();
  const messagesQuery = useQuery({
    queryKey: channelKeys.messages(channel.id),
    queryFn: ({ signal }) => channelsApi.messages(channel.id, signal),
    refetchInterval: 4000,
  });
  const role = useMutation({
    mutationFn: ({ userId, next }: { userId: string; next: ParticipantRole }) =>
      channelsApi.setParticipant(channel.platform, userId, next),
    onSuccess: () =>
      client.invalidateQueries({ queryKey: channelKeys.messages(channel.id) }),
  });
  const botName = (id?: string | null) =>
    channel.seats.find((entry) => entry.botId === id)?.botName ?? id ?? "bot";

  return (
    <div className="flex flex-col gap-2">
      <h3 className="text-sm font-medium">Recent messages</h3>
      {role.error ? <ErrorNotice error={role.error} /> : null}
      <AsyncContent
        pending={messagesQuery.isPending}
        error={messagesQuery.error}
        retry={messagesQuery.refetch}
      >
        <ol className="flex flex-col gap-2" aria-label="Channel messages">
          {(messagesQuery.data ?? [])
            .filter((message) => message.state !== "skipped")
            .map((message) => (
              <MessageRow
                key={message.id}
                message={message}
                botName={botName}
                onRole={(userId, next) => role.mutate({ userId, next })}
              />
            ))}
        </ol>
      </AsyncContent>
    </div>
  );
}

function MessageRow({
  message,
  botName,
  onRole,
}: {
  message: ChannelMessage;
  botName: (id?: string | null) => string;
  onRole: (userId: string, role: ParticipantRole) => void;
}) {
  const incoming = message.direction === "in";
  const author = incoming
    ? (message.senderName ?? "Someone")
    : botName(message.botId);
  const canSetRole =
    incoming && message.senderUserId && message.senderRole !== "operator";
  return (
    <li className="flex flex-col gap-1 rounded-md border border-hair px-3 py-2 text-sm">
      <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        <span className="font-medium text-foreground">{author}</span>
        {incoming ? (
          <Badge variant="outline">{message.senderRole ?? "customer"}</Badge>
        ) : (
          <Badge variant="outline">bot</Badge>
        )}
        {message.state === "held" || message.state === "failed" ? (
          <Badge
            variant={message.state === "failed" ? "destructive" : "attention"}
          >
            {message.state}
          </Badge>
        ) : null}
        <time dateTime={message.createdAt}>
          {new Date(message.createdAt).toLocaleString()}
        </time>
        {canSetRole ? (
          <div className="ml-auto w-28">
            <FormSelect
              id={`role-${message.id}`}
              options={PARTICIPANT_ROLES}
              value={
                (message.senderRole as ParticipantRole | undefined) ??
                "customer"
              }
              onValueChange={(next) =>
                onRole(message.senderUserId!, next as ParticipantRole)
              }
            />
          </div>
        ) : null}
      </div>
      <p className="whitespace-pre-wrap break-words">{message.text}</p>
      {message.error ? (
        <p className="text-xs text-muted-foreground">{message.error}</p>
      ) : null}
    </li>
  );
}
