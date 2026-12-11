export type SlideMeta = { id: string; label: string; narration: string[] };

export const SLIDES: SlideMeta[] = [
  {
    id: "top",
    label: "Intro",
    narration: [
      "Hi, I'm Rex. In RushDino, I'm your assistant.",
      "This is the app. Ask for something and the team gets to work.",
      "When a choice is yours, I ask you in the chat. You'll see that in a moment.",
    ],
  },
  {
    id: "agents",
    label: "Agents",
    narration: [
      "This is my team. A new install starts with just me.",
      "When a job needs a specialist, I hand it off. Add teammates with their own instructions.",
      "These four are samples. Tap a card to see what each one does.",
    ],
  },
  {
    id: "memory",
    label: "Memory",
    narration: [
      "Tell me how you like things done once, and I'll remember it.",
      "You can read, edit or forget anything I know. Try forgetting one.",
    ],
  },
  {
    id: "learning",
    label: "Learning",
    narration: [
      "When things are quiet, I dream: I look back over our chats for things worth keeping.",
      "Routine memory changes I make myself. Changes that reach the team wait for your OK. Try one.",
      "Changed your mind? Undo it.",
    ],
  },
  {
    id: "tokens",
    label: "Tokens",
    narration: [
      "I reuse what I've already read, so each task needs fewer tokens.",
      "Long chats get trimmed down so they don't keep growing.",
      "And every call logs what it cost, so you can see where it went.",
    ],
  },
  {
    id: "models",
    label: "Models",
    narration: [
      "I run on OpenAI. Sign in with your ChatGPT account, or use an API key.",
      "There's no model picker in chat. RushDino chooses the model.",
      "When I hand a job to a teammate, I pick a tier: fast, balanced or deep.",
    ],
  },
  {
    id: "safety",
    label: "Safety",
    narration: [
      "I check every command before it runs, and risky ones wait for you. Try one.",
      "Commands can write only inside their agent's workspace.",
      "One switch stops all autonomous work at once.",
    ],
  },
  {
    id: "start",
    label: "Get started",
    narration: [
      "The Mac download is coming soon, with Windows after that.",
      "Follow along on GitHub so you don't miss it. See you soon!",
    ],
  },
];

export function slideIndex(id: string) {
  return Math.max(0, SLIDES.findIndex((s) => s.id === id));
}
