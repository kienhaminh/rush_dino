import type { ChannelConversation, TelegramPairing } from "./api";

export function conversationTitle(
  channel: ChannelConversation,
  users: TelegramPairing["paired_users"] = [],
) {
  const privateChat = /^Telegram chat (\d+)$/.exec(channel.title);
  if (!privateChat) return channel.title;
  const account = users.find((user) => String(user.user_id) === privateChat[1]);
  return (
    account?.display_name?.trim() ||
    (account?.username ? `@${account.username}` : "Private chat")
  );
}
