import type { Span } from "../chat/MessageTrace";
import {
  direct,
  group,
  orchestrate,
  telegramChats,
  type TelegramChat,
} from "./conversationScript";
import { sampleSpan, traceStart } from "./sampleTraces";

// What the Mac app and the web show for a conversation that lives outside
// them: the Telegram chats, and the sessions the orchestrator starts. Each
// message in or out is a log line, and each run Dino does shows its trace.
// All times are ms on the page clock.

/** A tool or model call in a run, from `from` until `to` on the page clock. */
type Step = {
  name: string;
  from: number;
  to: number;
  input?: Record<string, unknown>;
  status?: "ok" | "error";
  /** A `delegate` call: the teammate and the steps it runs on its own. */
  team?: { agent: string; steps: Step[] };
};

export type ChannelRun = {
  id: string;
  /** When the run starts on the page clock. */
  start: number;
  end: number;
  /** Spans offset from `start`, the way `traceAt` replays them. */
  spans: Span[];
};

function run(
  id: string,
  title: string,
  start: number,
  end: number,
  steps: Step[],
  status: "ok" | "error" = "ok",
): ChannelRun {
  const rootId = `spn_${id}_0`;
  const span = (step: Step, spanId: string, parent: string): Span[] => {
    const call = sampleSpan(
      spanId,
      parent,
      step.name === "llm" ? "llm_call" : "tool_call",
      step.name === "llm" ? "tool_loop" : step.name,
      step.status ?? "ok",
      step.from - start,
      step.to - step.from,
      step.input ? { inputExcerpt: JSON.stringify(step.input) } : {},
    );
    if (!step.team) return [call];
    // `delegate` opens a delegation span named for the teammate; the
    // teammate's own calls hang under it.
    const runId = `${spanId}_d`;
    return [
      call,
      sampleSpan(
        runId,
        spanId,
        "delegation",
        step.team.agent,
        step.status ?? "ok",
        step.from - start,
        step.to - step.from,
        { agentId: step.team.agent },
      ),
      ...step.team.steps.flatMap((inner, index) =>
        span(inner, `${spanId}_${index + 1}`, runId).map((nested) => ({
          ...nested,
          agentId: step.team!.agent,
        })),
      ),
    ];
  };
  return {
    id,
    start,
    end,
    spans: [
      sampleSpan(rootId, null, "request", title, status, 0, end - start),
      ...steps.flatMap((step, index) =>
        span(step, `spn_${id}_${index + 1}`, rootId),
      ),
    ],
  };
}

export type ChannelItem =
  | {
      kind: "in";
      at: number;
      /** Who sent it: you, a teammate, or Dino handing a session its task. */
      author: string;
      text: string;
      via: string;
      reaction?: number;
      /** Sent while Dino works, to change what it is doing. */
      steers?: boolean;
    }
  | { kind: "out"; at: number; text: string; via: string }
  | { kind: "run"; at: number; run: ChannelRun }
  | { kind: "log"; at: number; text: string };

export type Channel = {
  id: string;
  name: string;
  /** Where its messages come from and go to. */
  via: string;
  items: ChannelItem[];
};

const s = orchestrate;

const directRuns = [
  run("tgd1", "Add the journal lock line", direct.sent, direct.reply, [
    { name: "llm", from: direct.sent, to: direct.sent + 300 },
    {
      name: "read",
      from: direct.sent + 300,
      to: direct.sent + 600,
      input: { path: "docs/recovery-guide.md" },
    },
    {
      name: "edit",
      from: direct.sent + 600,
      to: direct.sent + 1200,
      input: {
        path: "docs/recovery-guide.md",
        oldText: "3. Replay the journal.",
        newText:
          "3. Take the journal lock (`recovery::journal_lock`).\n4. Replay the journal.",
      },
    },
    {
      name: "request_user_input",
      // Dino asks as this step starts, so it sits above the question.
      from: direct.question - 100,
      to: direct.answered,
      input: { question: "New branch or main?" },
    },
    {
      name: "bash",
      from: direct.answered + 100,
      to: direct.answered + 1600,
      input: {
        command:
          'git switch -c docs/journal-lock && git commit -am "Document the journal lock"',
      },
    },
    // Your message joins the run at its next step instead of starting one.
    {
      name: "user_message",
      from: direct.answered + 1600,
      to: direct.answered + 1700,
      input: { text: "Push it too" },
    },
    {
      name: "bash",
      from: direct.answered + 1700,
      to: direct.answered + 2800,
      input: { command: "git push -u origin docs/journal-lock" },
    },
    { name: "llm", from: direct.answered + 2800, to: direct.reply },
  ]),
  run("tgo1", "Get 0.9.3 ready", s.sent, s.summary, [
    // Both sessions start before Dino tells you the plan.
    { name: "llm", from: s.sent, to: s.plan - 400 },
    {
      name: "session_manage",
      from: s.plan - 400,
      to: s.plan - 200,
      input: { action: "create", title: "Tests" },
    },
    {
      name: "session_manage",
      from: s.plan - 200,
      to: s.plan - 10,
      input: { action: "create", title: "Changelog" },
    },
    { name: "agent_inbox", from: s.plan, to: s.changelogDone },
    {
      name: "session_manage",
      from: s.changelogDone,
      to: s.notesStart,
      input: { action: "create", title: "Release notes" },
    },
    { name: "agent_inbox", from: s.notesStart, to: s.asked },
    {
      name: "user_message",
      from: s.asked,
      to: s.asked + 200,
      input: { text: "How's it going?" },
    },
    {
      name: "session_manage",
      from: s.asked + 200,
      to: s.status - 100,
      input: { action: "get" },
    },
    { name: "agent_inbox", from: s.status, to: s.testsFailed },
    { name: "llm", from: s.testsFailed, to: s.failure },
    {
      name: "session_manage",
      from: s.failure,
      to: s.fixStart,
      input: { action: "create", title: "Fix journal_lock" },
    },
    { name: "agent_inbox", from: s.fixStart, to: s.fixDone },
    {
      name: "session_send",
      from: s.fixDone,
      to: s.rerunStart,
      input: { session: "Tests", message: "Rerun the suite" },
    },
    { name: "agent_inbox", from: s.rerunStart, to: s.rerunDone },
    { name: "llm", from: s.rerunDone, to: s.summary },
  ]),
];

// Dino asks the team's QA agent, which checks CI and the test report on
// its own while Dino waits for its answer.
const groupRun = run("tgg1", "Is main green?", group.sent, group.reply, [
  { name: "llm", from: group.sent, to: group.sent + 400 },
  {
    name: "delegate",
    from: group.delegate,
    to: group.delegated,
    input: {
      agent_name: "pocket-rex",
      task: "Check whether main is green: the latest CI run and its test report.",
    },
    team: {
      agent: "pocket-rex",
      steps: [
        { name: "llm", from: group.delegate + 100, to: group.delegate + 600 },
        {
          name: "github__list_workflow_runs",
          from: group.delegate + 600,
          to: group.delegate + 1800,
          input: { branch: "main", per_page: 1 },
        },
        {
          name: "web_fetch",
          from: group.delegate + 1800,
          to: group.delegate + 2600,
          input: {
            url: "https://github.com/rushdino/rushdino/actions/runs/9812/artifacts",
          },
        },
        {
          name: "read",
          from: group.delegate + 2600,
          to: group.delegate + 3000,
          input: { path: "target/nextest/report.xml" },
        },
        {
          name: "llm",
          from: group.delegate + 3000,
          to: group.delegated - 100,
        },
      ],
    },
  },
  { name: "llm", from: group.delegated, to: group.reply },
]);

/**
 * A run cut where a message lands mid-run, such as Dino's question, your
 * answer or a steer, so each part of the trace sits between the messages
 * around it. A part keeps the steps that start in it and lasts until they end.
 */
function runParts(item: ChannelRun, cuts: number[]): ChannelItem[] {
  const root = item.spans[0];
  // The run's own steps; a teammate's steps stay with the call that asked.
  const steps = item.spans.filter((span) => span.parentSpanId === root!.spanId);
  const below = (span: Span): Span[] =>
    item.spans
      .filter((child) => child.parentSpanId === span.spanId)
      .flatMap((child) => [child, ...below(child)]);
  const at = (span: Span) =>
    item.start + Date.parse(span.startedAt) - traceStart;
  const ends = (span: Span) => at(span) + (span.durationMs ?? 0);
  const bounds = [
    item.start,
    ...cuts.filter((cut) => cut > item.start && cut < item.end),
    item.end,
  ];
  const taken = new Set<Span>();
  const parts: ChannelItem[] = [];
  for (let index = 0; index < bounds.length - 1; index += 1) {
    const from = bounds[index]!;
    const to = bounds[index + 1]!;
    const last = index === bounds.length - 2;
    // A step that starts as a message lands belongs after it.
    const own = steps.filter(
      (span) => !taken.has(span) && at(span) >= from && (last || at(span) < to),
    );
    if (own.length === 0) continue;
    own.forEach((span) => taken.add(span));
    const end = last ? item.end : Math.max(to, ...own.map(ends));
    const id = `${root!.spanId}_${index}`;
    parts.push({
      kind: "run",
      at: from,
      run: {
        id: `${item.id}_${index}`,
        start: item.start,
        end,
        spans: [
          {
            ...root!,
            spanId: id,
            startedAt: new Date(traceStart + from - item.start).toISOString(),
            endedAt: new Date(traceStart + end - item.start).toISOString(),
            durationMs: end - from,
          },
          ...own.flatMap((span) => [
            { ...span, parentSpanId: id },
            ...below(span),
          ]),
        ],
      },
    });
  }
  return parts;
}

/** A Telegram chat as a log: messages in and out, with Dino's runs. */
function telegramChannel(
  id: string,
  name: string,
  chat: TelegramChat,
  runs: ChannelRun[],
  logs: { at: number; text: string }[] = [],
): Channel {
  const via = "Telegram";
  const items: ChannelItem[] = [
    ...chat.messages.map((message): ChannelItem =>
      message.from === "dino"
        ? { kind: "out", at: message.at, text: message.text, via }
        : {
            kind: "in",
            at: message.at,
            author: message.author ?? "You",
            text: message.text,
            via,
            reaction: message.reaction,
            steers: message.steers,
          },
    ),
    ...runs.flatMap((item) =>
      runParts(
        item,
        chat.messages.map((message) => message.at),
      ),
    ),
    ...logs.map((log): ChannelItem => ({ kind: "log", ...log })),
  ];
  // A message comes before the run part it starts.
  const order = { in: 0, out: 1, log: 2, run: 3 };
  items.sort((a, b) => a.at - b.at || order[a.kind] - order[b.kind]);
  return { id, name, via, items };
}

/** A session the orchestrator started: its task, its run, its result. */
function sessionChannel(
  id: string,
  name: string,
  turns: { task: string; result: string; run: ChannelRun }[],
): Channel {
  const via = "Dino · orchestrator";
  return {
    id,
    name,
    via,
    items: turns.flatMap(({ task, result, run: item }): ChannelItem[] => [
      { kind: "in", at: item.start, author: "Dino", text: task, via },
      { kind: "run", at: item.start, run: item },
      { kind: "out", at: item.end, text: result, via },
    ]),
  };
}

export const channels: Record<string, Channel> = {
  direct: telegramChannel(
    "direct",
    "Telegram · Direct",
    telegramChats.direct,
    directRuns,
  ),
  group: telegramChannel(
    "group",
    "Telegram · Release team",
    telegramChats.group,
    [groupRun],
    [
      {
        at: group.silent,
        text: "Not addressed to RushDino, so no run started",
      },
    ],
  ),
  tests: sessionChannel("tests", "Tests", [
    {
      task: "Run the full test suite and report what fails.",
      result:
        "411 of 412 tests pass. recovery::journal_lock failed: the lock was released before the replay finished.",
      run: run(
        "ses_t1",
        "Run the full test suite",
        s.spawn,
        s.testsFailed,
        [
          {
            name: "bash",
            from: s.spawn + 100,
            to: s.testsFailed - 200,
            input: { command: "cargo test --workspace" },
            status: "error",
          },
          { name: "llm", from: s.testsFailed - 200, to: s.testsFailed },
        ],
        "ok",
      ),
    },
    {
      task: "Rerun the suite.",
      result: "All 412 tests pass.",
      run: run("ses_t2", "Rerun the suite", s.rerunStart, s.rerunDone, [
        {
          name: "bash",
          from: s.rerunStart + 100,
          to: s.rerunDone - 200,
          input: { command: "cargo test --workspace" },
        },
        { name: "llm", from: s.rerunDone - 200, to: s.rerunDone },
      ]),
    },
  ]),
  changelog: sessionChannel("changelog", "Changelog", [
    {
      task: "Update CHANGELOG.md with everything since v0.9.2.",
      result: "Added 14 entries to CHANGELOG.md.",
      run: run("ses_c1", "Update the changelog", s.spawn, s.changelogDone, [
        {
          name: "bash",
          from: s.spawn + 100,
          to: s.spawn + 900,
          input: { command: "git log v0.9.2..HEAD --oneline" },
        },
        { name: "llm", from: s.spawn + 900, to: s.spawn + 2200 },
        {
          name: "edit",
          from: s.spawn + 2200,
          to: s.changelogDone - 300,
          input: {
            path: "CHANGELOG.md",
            oldText: "## Unreleased",
            newText: `## 0.9.3\n${"- entry\n".repeat(13)}- entry`,
          },
        },
        { name: "llm", from: s.changelogDone - 300, to: s.changelogDone },
      ]),
    },
  ]),
  notes: sessionChannel("notes", "Release notes", [
    {
      task: "Draft the 0.9.3 release notes from the new changelog.",
      result: "Drafted docs/releases/0.9.3.md.",
      run: run("ses_n1", "Draft the release notes", s.notesStart, s.notesDone, [
        {
          name: "read",
          from: s.notesStart + 100,
          to: s.notesStart + 400,
          input: { path: "CHANGELOG.md" },
        },
        { name: "llm", from: s.notesStart + 400, to: s.notesDone - 700 },
        {
          name: "write",
          from: s.notesDone - 700,
          to: s.notesDone - 200,
          input: { path: "docs/releases/0.9.3.md" },
        },
        { name: "llm", from: s.notesDone - 200, to: s.notesDone },
      ]),
    },
  ]),
  fix: sessionChannel("fix", "Fix journal_lock", [
    {
      task: "Fix the failing recovery::journal_lock test.",
      result:
        "Fixed: the lock is now held until the replay finishes. recovery::journal_lock passes.",
      run: run("ses_f1", "Fix journal_lock", s.fixStart, s.fixDone, [
        {
          name: "read",
          from: s.fixStart + 100,
          to: s.fixStart + 400,
          input: { path: "crates/server/src/recovery/lock.rs" },
        },
        { name: "llm", from: s.fixStart + 400, to: s.fixStart + 1000 },
        {
          name: "edit",
          from: s.fixStart + 1000,
          to: s.fixStart + 1500,
          input: {
            path: "crates/server/src/recovery/lock.rs",
            oldText: "drop(guard);\nreplay(&journal)?;",
            newText: "replay(&journal)?;\ndrop(guard);",
          },
        },
        {
          name: "bash",
          from: s.fixStart + 1500,
          to: s.fixDone - 200,
          input: {
            command: "cargo test -p rushdino-server recovery::journal_lock",
          },
        },
        { name: "llm", from: s.fixDone - 200, to: s.fixDone },
      ]),
    },
  ]),
};

/** Items that have happened by `time`. */
export function itemsAt(channel: Channel, time: number) {
  return channel.items.filter((item) => time >= item.at);
}
