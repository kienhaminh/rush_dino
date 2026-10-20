import type { InputRequest } from "../chat/api";
import { storyTimes, thinkingStories } from "./sampleTraces";

// One day with Dino across every place it answers: the Mac app and the web
// chat share the Main conversation, so each mirrors the other; Telegram gets
// its own conversation and plain-text replies. All times are ms on one clock.

const typingMs = 1400;
const gapMs = 1200;

export const desktopStory = thinkingStories.answers;
export const webStory = thinkingStories.researches;

const desktopTyping = 0;
export const desktopSent = desktopTyping + typingMs;
const desktopEnd = desktopSent + storyTimes(desktopStory).end;

const webTyping = desktopEnd + gapMs;
export const webSent = webTyping + typingMs;
const webEnd = webSent + storyTimes(webStory).end;

const directTyping = webEnd + gapMs;
const directSent = directTyping + typingMs;
export const direct = {
  sent: directSent,
  reaction: directSent + 300,
  typing: directSent + 500,
  input: directSent + 1600,
  notificationClosed: directSent + 3400,
  answering: directSent + 3600,
  answered: directSent + 4200,
  reply: directSent + 6800,
};

const groupStart = direct.reply + gapMs;
const groupTyping = groupStart + 1800;
const groupSent = groupTyping + typingMs;
export const group = {
  start: groupStart,
  teammate: groupStart + 600,
  silent: groupStart + 1400,
  sent: groupSent,
  reaction: groupSent + 300,
  typing: groupSent + 500,
  reply: groupSent + 2600,
};

export const conversationEnd = group.reply + 1000;

export type Surface = "desktop" | "web" | "telegram";

/** Text being typed into a surface's composer, by time. */
export const drafts: {
  surface: Surface;
  from: number;
  to: number;
  text: string;
}[] = [
  {
    surface: "desktop",
    from: desktopTyping,
    to: desktopSent,
    text: desktopStory.question.content,
  },
  {
    surface: "web",
    from: webTyping,
    to: webSent,
    text: webStory.question.content,
  },
  {
    surface: "telegram",
    from: directTyping,
    to: direct.sent,
    text: "Add a line about the journal lock to the recovery guide and commit it.",
  },
  {
    surface: "telegram",
    from: groupTyping,
    to: group.sent,
    text: "@rushdino_bot is main green?",
  },
];

export function draftAt(surface: Surface, time: number) {
  const draft = drafts.find(
    (item) => item.surface === surface && time >= item.from && time < item.to,
  );
  if (!draft) return "";
  const share = (time - draft.from) / (draft.to - draft.from);
  return draft.text.slice(0, Math.ceil(share * draft.text.length));
}

export const inputTitle = "Choose the branch for the guide fix";

export const telegramInputRequest: InputRequest = {
  requestId: "scenario-telegram-question",
  payload: {
    spec: {
      title: inputTitle,
      description: "Asked from Telegram · Direct. Dino commits once you pick.",
      submitLabel: "Answer",
      fields: [
        {
          name: "branch",
          label: "Branch",
          type: "radio",
          required: true,
          defaultValue: "docs/journal-lock",
          options: [
            { label: "docs/journal-lock (new)", value: "docs/journal-lock" },
            { label: "main", value: "main" },
          ],
        },
      ],
    },
  },
};

export type TelegramMessage = {
  id: string;
  at: number;
  from: "you" | "dino" | "teammate";
  author?: string;
  text: string;
  /** When the bot's 👍 lands on this message. */
  reaction?: number;
};

export type TelegramChat = {
  name: string;
  status: string;
  /** Bot "typing…" runs from `typing[0]` until `typing[1]`. */
  typing: [number, number];
  messages: TelegramMessage[];
};

export const telegramChats: { direct: TelegramChat; group: TelegramChat } = {
  direct: {
    name: "RushDino",
    status: "bot",
    typing: [direct.typing, direct.reply],
    messages: [
      {
        id: "tg-1",
        at: direct.sent,
        from: "you",
        text: drafts[2]!.text,
        reaction: direct.reaction,
      },
      {
        id: "tg-2",
        at: direct.input,
        from: "dino",
        text: `RushDino needs your input: ${inputTitle}. Continue in the RushDino desktop app.`,
      },
      {
        id: "tg-3",
        at: direct.reply,
        from: "dino",
        text: "Done. I added a line about the journal lock to docs/recovery-guide.md and committed it to docs/journal-lock (3f2a91c).",
      },
    ],
  },
  group: {
    name: "Release team",
    status: "3 members",
    typing: [group.typing, group.reply],
    messages: [
      {
        id: "tg-g1",
        at: group.teammate,
        from: "teammate",
        author: "Linh",
        text: "Anyone tried the new build yet?",
      },
      {
        id: "tg-g2",
        at: group.sent,
        from: "you",
        text: drafts[3]!.text,
        reaction: group.reaction,
      },
      {
        id: "tg-g3",
        at: group.reply,
        from: "dino",
        text: "Yes. The last run on main passed all 412 tests 20 minutes ago.",
      },
    ],
  },
};

export type Chapter = { id: string; label: string; at: number };

export const chapters: Chapter[] = [
  { id: "desktop", label: "Mac app", at: desktopTyping },
  { id: "web", label: "Web", at: webTyping },
  { id: "telegram", label: "Telegram", at: directTyping },
  { id: "group", label: "Group", at: groupStart },
];

export type ScriptEvent = { at: number; surface: Surface; text: string };

/** What happens between the surfaces, in order. */
export const events: ScriptEvent[] = [
  { at: desktopTyping, surface: "desktop", text: "You ask in the Mac app" },
  {
    at: desktopSent,
    surface: "web",
    text: "The web chat shows the same turn: both read the Main conversation",
  },
  {
    at: desktopSent + desktopStory.end,
    surface: "desktop",
    text: "The answer streams to the Mac app and the web at once",
  },
  { at: webTyping, surface: "web", text: "You follow up from the browser" },
  {
    at: webSent,
    surface: "desktop",
    text: "The Mac app mirrors the web turn and its research steps",
  },
  { at: directTyping, surface: "telegram", text: "You message the bot" },
  {
    at: direct.reaction,
    surface: "telegram",
    text: "The bot reacts 👍 so you know it got the message",
  },
  {
    at: direct.typing,
    surface: "telegram",
    text: "“typing…” repeats while the run works; Telegram gets no steps",
  },
  {
    at: direct.input,
    surface: "desktop",
    text: "Dino needs input: Telegram gets a notice, the Mac app shows the question",
  },
  {
    at: direct.answered,
    surface: "desktop",
    text: "You answer on the Mac and the run carries on",
  },
  {
    at: direct.reply,
    surface: "telegram",
    text: "The final reply goes back to Telegram as plain text",
  },
  {
    at: group.silent,
    surface: "telegram",
    text: "In a group, Dino stays silent unless you address it",
  },
  {
    at: group.reply,
    surface: "telegram",
    text: "Mentioned by name, Dino replies in the group",
  },
];

/** The last item that has started by `time`. */
export function lastAt<T extends { at: number }>(items: T[], time: number) {
  let found: T | undefined;
  for (const item of items) if (time >= item.at) found = item;
  return found;
}
