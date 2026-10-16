export type SlideMeta = { id: string; label: string; narration: string[] };

export const SLIDES: SlideMeta[] = [
  {
    id: "top",
    label: "Intro",
    narration: [
      "Hi, I'm Rex. In RushDino, I'm your assistant.",
      "This is the app. Ask for something and the herd gets to work.",
      "When a choice is yours, I ask you in the chat. You'll see that in a moment.",
    ],
  },
  {
    id: "agents",
    label: "Agents",
    narration: [
      "This is my herd. Each dinosaur has one job.",
      "Need someone new? Hatch one with its own skills and instructions.",
      "Tap a card to see what each one does.",
    ],
  },
  {
    id: "workflows",
    label: "Workflows",
    narration: [
      "Give me a goal and I'll start with a first step. The Workflow grows as we learn more.",
      "When the team finds something new, it adds steps. Watch Ptera do it.",
      "Before the site changes, I ask you. Go ahead and answer.",
    ],
  },
  {
    id: "playbooks",
    label: "Playbooks",
    narration: [
      "Some jobs should go the same way every time. Describe the steps and I'll write a Playbook.",
      "Steps and checks always run in order. The team plans the details inside each one.",
      "It runs every Friday and asks before posting. Try answering it.",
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
      "Soon I'll learn from each day's work on my own.",
      "For now, you can test a change on two versions and keep the better one.",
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
    id: "messaging",
    label: "Messaging",
    narration: [
      "Soon you'll be able to message me from Telegram or WhatsApp.",
      "Send a task from your phone and I'll answer in the same chat.",
    ],
  },
  {
    id: "models",
    label: "Models",
    narration: [
      "Pick the model you like: OpenAI, Anthropic, or one on your own computer.",
      "Signing in with your ChatGPT or Claude account is coming soon.",
      "Coding jobs can go to Claude Code, with more coding agents on the way.",
    ],
  },
  {
    id: "safety",
    label: "Safety",
    narration: [
      "I check every command before it runs, and risky ones wait for you. Try one.",
      "One switch pauses every Workflow and automation at once.",
      "Experiments run in a sandbox, away from your real files.",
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
