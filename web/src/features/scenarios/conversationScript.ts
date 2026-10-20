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
  question: directSent + 1600,
  replyTyping: directSent + 2800,
  answered: directSent + 4000,
  answerReaction: directSent + 4300,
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

// Telegram again, for a bigger job: Dino plans it, runs sessions in
// parallel, keeps you posted, and answers you while they work.
const orchestrateStart = group.reply + gapMs;
const at = (ms: number) => orchestrateStart + ms;
export const orchestrate = {
  start: orchestrateStart,
  sent: at(1400),
  reaction: at(1700),
  plan: at(2600),
  spawn: at(2800),
  changelogDone: at(6200),
  notesStart: at(6300),
  askTyping: at(6600),
  asked: at(7600),
  askReaction: at(7900),
  status: at(8400),
  testsFailed: at(9000),
  failure: at(9300),
  fixStart: at(9500),
  notesDone: at(9800),
  fixDone: at(12400),
  rerunStart: at(12500),
  rerunDone: at(14600),
  summary: at(15400),
};

export const conversationEnd = orchestrate.summary + 1200;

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
    from: direct.replyTyping,
    to: direct.answered,
    text: "New branch is fine, go ahead",
  },
  {
    surface: "telegram",
    from: groupTyping,
    to: group.sent,
    text: "@rushdino_bot is main green?",
  },
  {
    surface: "telegram",
    from: orchestrate.start,
    to: orchestrate.sent,
    text: "Get 0.9.3 ready: run the full test suite, update the changelog and draft the release notes.",
  },
  {
    surface: "telegram",
    from: orchestrate.askTyping,
    to: orchestrate.asked,
    text: "How's it going?",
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

export type TelegramMessage = {
  id: string;
  at: number;
  from: "you" | "dino" | "teammate";
  author?: string;
  text: string;
  /** When the bot's 👍 lands on this message. */
  reaction?: number;
  /** Not built yet: the scenario shows the intended design. */
  planned?: boolean;
};

export type TelegramChat = {
  name: string;
  status: string;
  /** Bot "typing…" shows from the start to the end of each range. */
  typing: [number, number][];
  messages: TelegramMessage[];
};

export const telegramChats: { direct: TelegramChat; group: TelegramChat } = {
  direct: {
    name: "RushDino",
    status: "bot",
    // No "typing…" while Dino waits for your reply.
    typing: [
      [direct.typing, direct.question],
      [direct.answerReaction, direct.reply],
      [orchestrate.reaction, orchestrate.plan],
      [orchestrate.askReaction, orchestrate.status],
      [orchestrate.rerunDone, orchestrate.summary],
    ],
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
        at: direct.question,
        from: "dino",
        text: "I've drafted the line. Should I commit it to a new branch, docs/journal-lock, or straight to main?",
        planned: true,
      },
      {
        id: "tg-2b",
        at: direct.answered,
        from: "you",
        text: drafts[3]!.text,
        reaction: direct.answerReaction,
      },
      {
        id: "tg-3",
        at: direct.reply,
        from: "dino",
        text: "Done. I added a line about the journal lock to docs/recovery-guide.md and committed it to docs/journal-lock (3f2a91c).",
      },
      {
        id: "tg-o1",
        at: orchestrate.sent,
        from: "you",
        text: drafts[5]!.text,
        reaction: orchestrate.reaction,
      },
      {
        id: "tg-o2",
        at: orchestrate.plan,
        from: "dino",
        text: "On it. I'm running this as 3 sessions: Tests and Changelog start now, Release notes starts once the changelog is done. I'll keep you posted.",
        planned: true,
      },
      {
        id: "tg-o3",
        at: orchestrate.asked,
        from: "you",
        text: drafts[6]!.text,
        reaction: orchestrate.askReaction,
      },
      {
        id: "tg-o4",
        at: orchestrate.status,
        from: "dino",
        text: "Changelog is done (14 entries). Tests are about 70% through, and the release notes are being written from the changelog.",
        planned: true,
      },
      {
        id: "tg-o5",
        at: orchestrate.failure,
        from: "dino",
        text: "411 of 412 tests pass; recovery::journal_lock failed. I've started a session to fix it and will rerun the suite.",
        planned: true,
      },
      {
        id: "tg-o6",
        at: orchestrate.summary,
        from: "dino",
        text: "0.9.3 is ready. All 412 tests pass after the journal_lock fix, CHANGELOG.md has 14 new entries, and the release notes are in docs/releases/0.9.3.md. Want me to tag and push it?",
      },
    ],
  },
  group: {
    name: "Release team",
    status: "3 members",
    typing: [[group.typing, group.reply]],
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
        text: drafts[4]!.text,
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
  { id: "orchestrate", label: "Orchestrate", at: orchestrateStart },
];

export type ScriptEvent = {
  at: number;
  surface: Surface;
  text: string;
  /** Not built yet: the scenario shows the intended design. */
  planned?: boolean;
};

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
    at: direct.question,
    surface: "telegram",
    text: "Dino needs a decision, so it asks in the chat like a person would",
    planned: true,
  },
  {
    at: direct.answered,
    surface: "telegram",
    text: "Your next message is the go-ahead: Dino reads it and carries on, no desktop needed",
    planned: true,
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
  {
    at: orchestrate.plan,
    surface: "telegram",
    text: "For a bigger job, Dino plans it and tells you the plan before starting",
    planned: true,
  },
  {
    at: orchestrate.spawn,
    surface: "telegram",
    text: "Dino starts sessions in parallel and waits on them, not on you",
    planned: true,
  },
  {
    at: orchestrate.status,
    surface: "telegram",
    text: "Ask any time: Dino answers with live status while the sessions run",
    planned: true,
  },
  {
    at: orchestrate.failure,
    surface: "telegram",
    text: "A session fails: Dino tells you and starts a fix session on its own",
    planned: true,
  },
  {
    at: orchestrate.summary,
    surface: "telegram",
    text: "All sessions done: one summary, and Dino proposes the next step",
  },
];

export type SessionState = "running" | "waiting" | "done" | "failed";

/** A stretch of one lane: what it is doing from `from` until `to`. */
export type SessionSegment = {
  from: number;
  to: number;
  state: SessionState;
  label: string;
};

/** The orchestrator or one session it started. */
export type SessionLane = {
  id: string;
  name: string;
  segments: SessionSegment[];
};

export const sessionLanes: SessionLane[] = [
  {
    id: "dino",
    name: "Dino · orchestrator",
    segments: [
      {
        from: orchestrate.sent,
        to: orchestrate.spawn,
        state: "running",
        label: "Plans the work",
      },
      {
        from: orchestrate.spawn,
        to: orchestrate.rerunDone,
        state: "waiting",
        label: "Watches the sessions, replies to you",
      },
      {
        from: orchestrate.rerunDone,
        to: orchestrate.summary,
        state: "running",
        label: "Writes the summary",
      },
    ],
  },
  {
    id: "tests",
    name: "Tests",
    segments: [
      {
        from: orchestrate.spawn,
        to: orchestrate.testsFailed,
        state: "running",
        label: "cargo test --workspace",
      },
      {
        from: orchestrate.testsFailed,
        to: orchestrate.rerunStart,
        state: "failed",
        label: "1 failed: recovery::journal_lock",
      },
      {
        from: orchestrate.rerunStart,
        to: orchestrate.rerunDone,
        state: "running",
        label: "Reruns the suite",
      },
    ],
  },
  {
    id: "changelog",
    name: "Changelog",
    segments: [
      {
        from: orchestrate.spawn,
        to: orchestrate.changelogDone,
        state: "running",
        label: "git log v0.9.2.. → CHANGELOG.md",
      },
    ],
  },
  {
    id: "notes",
    name: "Release notes",
    segments: [
      {
        from: orchestrate.spawn,
        to: orchestrate.notesStart,
        state: "waiting",
        label: "Waits for the changelog",
      },
      {
        from: orchestrate.notesStart,
        to: orchestrate.notesDone,
        state: "running",
        label: "Drafts docs/releases/0.9.3.md",
      },
    ],
  },
  {
    id: "fix",
    name: "Fix journal_lock",
    segments: [
      {
        from: orchestrate.fixStart,
        to: orchestrate.fixDone,
        state: "running",
        label: "Edits recovery/lock.rs, reruns the test",
      },
    ],
  },
];

/** Messages the orchestrator sends while the sessions work. */
export const progressMessages = telegramChats.direct.messages.filter(
  (message) => message.from === "dino" && message.at >= orchestrate.plan,
);

/** What a lane is doing at `time`; null before it starts. */
export function laneStatus(lane: SessionLane, time: number) {
  const first = lane.segments[0];
  if (!first || time < first.from) return null;
  const segment = lane.segments.find(
    (item) => time >= item.from && time < item.to,
  );
  if (segment) return segment;
  const last = lane.segments[lane.segments.length - 1]!;
  return time >= last.to
    ? { ...last, state: "done" as const, label: "Done" }
    : null;
}

/** The last item that has started by `time`. */
export function lastAt<T extends { at: number }>(items: T[], time: number) {
  let found: T | undefined;
  for (const item of items) if (time >= item.at) found = item;
  return found;
}
