import type { Span, Trace, TraceNode } from "../chat/MessageTrace";
import type { Message as ChatMessage } from "../chat/api";
import type { AnswerSource } from "../chat/StreamingAnswer";
import { answerLength } from "../chat/answerText";

// Recorded requests the UI kit and the scenario page replay.

export const traceStart = Date.parse("2026-10-20T15:42:30Z");

export function sampleSpan(
  spanId: string,
  parentSpanId: string | null,
  kind: string,
  name: string,
  status: string,
  offsetMs: number,
  durationMs: number | null,
  extra: Partial<Span> = {},
): Span {
  return {
    spanId,
    parentSpanId,
    kind,
    name,
    status,
    provider: null,
    model: null,
    agentId: "dino",
    failureClass: null,
    conversationId: "desktop",
    workflowId: null,
    nodeAttemptId: null,
    cronJobId: null,
    projectId: null,
    epochId: "epoch-14",
    authMethod: null,
    retentionPin: false,
    durationMs,
    promptTokens: null,
    completionTokens: null,
    cacheReadTokens: null,
    cacheWriteTokens: null,
    costMicroUsd: null,
    startedAt: new Date(traceStart + offsetMs).toISOString(),
    endedAt:
      durationMs == null
        ? null
        : new Date(traceStart + offsetMs + durationMs).toISOString(),
    inputExcerpt: null,
    outputExcerpt: null,
    attributes: null,
    ...extra,
  };
}

export const llmCall = (
  promptTokens: number,
  completionTokens: number,
  costMicroUsd: number,
): Partial<Span> => ({
  provider: "anthropic",
  model: "claude-sonnet-5-5",
  authMethod: "api_key",
  promptTokens,
  completionTokens,
  cacheReadTokens: 1280,
  cacheWriteTokens: 0,
  costMicroUsd,
});

// A request that reads two files, runs a command and times out. The
// scenario replays it: spans exist once started and stay running until done.
export const scenarioSpans = [
  sampleSpan(
    "spn_d31a90",
    null,
    "request",
    "Verify rollback notes",
    "error",
    0,
    9000,
    {
      inputExcerpt: "Verify the database migration rollback notes.",
      outputExcerpt: "Stopped: the command timed out after 6 s.",
    },
  ),
  sampleSpan(
    "spn_d31a91",
    "spn_d31a90",
    "llm_call",
    "tool_loop",
    "ok",
    0,
    1200,
    {
      ...llmCall(1620, 74, 4100),
      inputExcerpt: "System prompt · epoch-14 · 3 skills · user request",
      outputExcerpt: "file_read ×2: docs/recovery-guide.md, docs/rollback.md",
    },
  ),
  sampleSpan("spn_d31a92", "spn_d31a90", "tool_call", "read", "ok", 1200, 400, {
    inputExcerpt: '{ "path": "docs/recovery-guide.md" }',
    outputExcerpt:
      "## Recovery\nRestore the last backup, then replay the journal.",
  }),
  sampleSpan("spn_d31a93", "spn_d31a90", "tool_call", "read", "ok", 1600, 300, {
    inputExcerpt: '{ "path": "docs/rollback.md" }',
    outputExcerpt: "## Rollback\n1. Stop the server\n2. Run the down migration",
  }),
  sampleSpan(
    "spn_d31a94",
    "spn_d31a90",
    "llm_call",
    "tool_loop",
    "ok",
    1900,
    1000,
    {
      ...llmCall(2380, 52, 5200),
      inputExcerpt: "…tool results from 2 file_read calls",
      outputExcerpt:
        "command: cargo test -p rushdino-server --test it recovery::",
    },
  ),
  sampleSpan(
    "spn_d31a95",
    "spn_d31a90",
    "tool_call",
    "command",
    "error",
    2900,
    6100,
    {
      inputExcerpt:
        '{ "command": "cargo test -p rushdino-server --test it recovery::" }',
      outputExcerpt: "timed out after 6 s",
    },
  ),
  sampleSpan(
    "spn_d31a96",
    "spn_d31a95",
    "command",
    "cargo test -p rushdino-server --test it recovery::",
    "error",
    3000,
    6000,
    {
      failureClass: "timeout",
      retentionPin: true,
      inputExcerpt: "cargo test -p rushdino-server --test it recovery::",
      outputExcerpt: "running 6 tests\ntest recovery::restore_backup … ok",
    },
  ),
];
export const scenarioEnd = 9000;

export function traceAt(
  script: Span[],
  time: number,
  traceId = "tr_5f9be2a017c4",
): Trace {
  const spans = script
    .filter((span) => Date.parse(span.startedAt) - traceStart <= time)
    .map((span) => {
      const end = Date.parse(span.endedAt!) - traceStart;
      return end <= time
        ? span
        : {
            ...span,
            status: "running",
            durationMs: null,
            endedAt: null,
            failureClass: null,
            promptTokens: null,
            completionTokens: null,
            cacheReadTokens: null,
            cacheWriteTokens: null,
            costMicroUsd: null,
            outputExcerpt: null,
          };
    });
  return { traceId, root: sampleTree(spans, null)[0] ?? null, spans };
}

export function sampleTree(spans: Span[], parent: string | null): TraceNode[] {
  return spans
    .filter((span) => span.parentSpanId === parent)
    .map((span) => ({ span, children: sampleTree(spans, span.spanId) }));
}

export const sampleTrace = traceAt(scenarioSpans, scenarioEnd);

export const chatDay = "2026-10-20T";

// The same kind of request, answered: it plans, reads five files, runs the
// tests and writes the reply.
export const thinkingSpans = [
  sampleSpan(
    "spn_e40b10",
    null,
    "request",
    "Run the recovery tests",
    "ok",
    0,
    8200,
  ),
  sampleSpan(
    "spn_e40b11",
    "spn_e40b10",
    "llm_call",
    "tool_loop",
    "ok",
    0,
    1300,
  ),
  ...[
    "docs/recovery-guide.md",
    "docs/rollback.md",
    "server/src/recovery/mod.rs",
    "server/src/recovery/backup.rs",
    "server/tests/it/recovery.rs",
  ].map((path, index) =>
    sampleSpan(
      `spn_e40b2${index}`,
      "spn_e40b10",
      "tool_call",
      "read",
      "ok",
      1300 + index * 350,
      300,
      { inputExcerpt: JSON.stringify({ path }) },
    ),
  ),
  sampleSpan(
    "spn_e40b12",
    "spn_e40b10",
    "llm_call",
    "tool_loop",
    "ok",
    3100,
    700,
  ),
  sampleSpan(
    "spn_e40b13",
    "spn_e40b10",
    "tool_call",
    "command",
    "ok",
    3800,
    2900,
    {
      inputExcerpt: JSON.stringify({
        command: "cargo test -p rushdino-server --test it recovery::",
      }),
    },
  ),
  sampleSpan(
    "spn_e40b14",
    "spn_e40b10",
    "llm_call",
    "tool_loop",
    "ok",
    6700,
    1500,
  ),
];
export const thinkingEnd = 8200;
export const thinkingSources: AnswerSource[] = [
  {
    name: "recovery-guide.md",
    title: "Recovery guide – restore and replay",
    detail: "docs/recovery-guide.md",
  },
  {
    name: "rollback.md",
    title: "Rollback notes for 0.9.2",
    detail: "docs/rollback.md",
  },
  {
    name: "mod.rs",
    title: "Recovery module entry point",
    detail: "server/src/recovery/mod.rs",
  },
  {
    name: "backup.rs",
    title: "Backup restore and checksum",
    detail: "server/src/recovery/backup.rs",
  },
  {
    name: "recovery.rs",
    title: "Recovery integration tests",
    detail: "server/tests/it/recovery.rs",
  },
];
export const thinkingAnswer = `**All 6 recovery tests pass**, and the rollback notes match the down migration [2,5].

- **Restore:** the backup is restored and its checksum checked before the journal replays [4].
- **Rollback:** stop the server, then run \`rushdino migrate down\` as the notes say [2].
- **Gap:** the guide doesn't mention the journal lock, which the module takes first [1,3].

Want me to add a line about the lock to the recovery guide?`;
// A research question: memory, web searches and pages, the code and a
// metrics command; the chart shows in the answer, not as a step.
export const researchSpans = [
  sampleSpan(
    "spn_f51c00",
    null,
    "request",
    "Why did turn latency go up?",
    "ok",
    0,
    9800,
  ),
  sampleSpan("spn_f51c01", "spn_f51c00", "llm_call", "tool_loop", "ok", 0, 900),
  sampleSpan(
    "spn_f51c02",
    "spn_f51c00",
    "tool_call",
    "memory_search",
    "ok",
    900,
    400,
    {
      inputExcerpt: JSON.stringify({ query: "turn latency regression" }),
    },
  ),
  ...[
    "tokio 1.44 scheduler latency regression",
    "reqwest pool idle timeout reconnect cost",
  ].map((query, index) =>
    sampleSpan(
      `spn_f51c1${index}`,
      "spn_f51c00",
      "tool_call",
      "web_search",
      "ok",
      1300 + index * 600,
      550,
      { inputExcerpt: JSON.stringify({ query }) },
    ),
  ),
  ...[
    "https://github.com/tokio-rs/tokio/releases/tag/tokio-1.44.0",
    "https://docs.rs/reqwest/latest/reqwest/struct.ClientBuilder.html",
    "https://www.rfc-editor.org/rfc/rfc9113",
  ].map((url, index) =>
    sampleSpan(
      `spn_f51c2${index}`,
      "spn_f51c00",
      "tool_call",
      "web_fetch",
      "ok",
      2500 + index * 450,
      400,
      { inputExcerpt: JSON.stringify({ url }) },
    ),
  ),
  sampleSpan("spn_f51c03", "spn_f51c00", "tool_call", "grep", "ok", 3850, 300, {
    inputExcerpt: JSON.stringify({
      pattern: "pool_idle_timeout",
      path: "crates",
    }),
  }),
  sampleSpan("spn_f51c04", "spn_f51c00", "tool_call", "read", "ok", 4150, 250, {
    inputExcerpt: JSON.stringify({ path: "crates/providers/src/http.rs" }),
  }),
  sampleSpan(
    "spn_f51c05",
    "spn_f51c00",
    "llm_call",
    "tool_loop",
    "ok",
    4400,
    700,
  ),
  sampleSpan(
    "spn_f51c06",
    "spn_f51c00",
    "tool_call",
    "command",
    "ok",
    5100,
    1300,
    {
      inputExcerpt: JSON.stringify({
        command: "rushdino metrics turn_latency_p95 --since 14d",
      }),
    },
  ),
  sampleSpan(
    "spn_f51c08",
    "spn_f51c00",
    "llm_call",
    "tool_loop",
    "ok",
    6400,
    3400,
  ),
];

// A change: Dino fetches an API, edits a file, creates an image, writes a
// new file, commits, and opens a pull request through the GitHub connector.
export const changeSpans = [
  sampleSpan(
    "spn_c80a00",
    null,
    "request",
    "Document the journal lock",
    "ok",
    0,
    9200,
  ),
  sampleSpan("spn_c80a01", "spn_c80a00", "llm_call", "tool_loop", "ok", 0, 800),
  sampleSpan(
    "spn_c80a02",
    "spn_c80a00",
    "tool_call",
    "web_fetch",
    "ok",
    800,
    600,
    {
      inputExcerpt: JSON.stringify({
        url: "https://api.github.com/repos/rushdino/rushdino/issues/412",
      }),
    },
  ),
  sampleSpan("spn_c80a03", "spn_c80a00", "tool_call", "read", "ok", 1400, 300, {
    inputExcerpt: JSON.stringify({ path: "docs/recovery-guide.md" }),
  }),
  sampleSpan("spn_c80a04", "spn_c80a00", "tool_call", "edit", "ok", 1700, 500, {
    inputExcerpt: JSON.stringify({
      path: "docs/recovery-guide.md",
      oldText: "3. Replay the journal.",
      newText:
        "3. Take the journal lock (`recovery::journal_lock`).\n4. Replay the journal.\n5. Release the lock.",
    }),
  }),
  sampleSpan(
    "spn_c80a05",
    "spn_c80a00",
    "tool_call",
    "image",
    "ok",
    2200,
    2600,
    {
      inputExcerpt: JSON.stringify({
        prompt: "Diagram: restore, take the journal lock, replay, release",
        filename: "journal-lock",
      }),
    },
  ),
  sampleSpan(
    "spn_c80a06",
    "spn_c80a00",
    "tool_call",
    "write",
    "ok",
    4800,
    300,
    {
      inputExcerpt: JSON.stringify({
        path: "docs/changelog.d/journal-lock.md",
      }),
    },
  ),
  sampleSpan("spn_c80a07", "spn_c80a00", "tool_call", "bash", "ok", 5100, 700, {
    inputExcerpt: JSON.stringify({
      command: 'git commit -am "Document the journal lock"',
    }),
  }),
  sampleSpan(
    "spn_c80a08",
    "spn_c80a00",
    "tool_call",
    "github__create_pull_request",
    "ok",
    5800,
    1600,
    {
      inputExcerpt: JSON.stringify({
        title: "Document the journal lock",
        head: "docs/journal-lock",
      }),
    },
  ),
  sampleSpan(
    "spn_c80a09",
    "spn_c80a00",
    "llm_call",
    "tool_loop",
    "ok",
    7400,
    1800,
  ),
];

export type ThinkingStory = {
  label: string;
  question: ChatMessage;
  spans: Span[];
  end: number;
  traceId: string;
  answer?: string;
  sources?: AnswerSource[];
  failure?: string;
  /** A chart the answer draws below its text in a wide chat. */
  chart?: AnswerChart;
};

export type AnswerChart = {
  label: string;
  labels: string[];
  /** Milliseconds per label. */
  values: number[];
  metrics: { label: string; value: string; detail?: string }[];
};

export const thinkingStories = {
  answers: {
    label: "Answers",
    question: {
      id: "ui-kit-user-2",
      role: "user",
      content: "Run the recovery tests and tell me what fails.",
      created_at: `${chatDay}17:40:00`,
    },
    spans: thinkingSpans,
    end: thinkingEnd,
    traceId: "tr_c27e5a19b0d4",
    answer: thinkingAnswer,
    sources: thinkingSources,
  },
  researches: {
    label: "Researches",
    question: {
      id: "ui-kit-user-3",
      role: "user",
      content: "Why did turn latency go up this week? Chart it.",
      created_at: `${chatDay}17:52:00`,
    },
    spans: researchSpans,
    end: 9800,
    traceId: "tr_9d03b7e61a25",
    answer: `**Turn latency p95 rose from 1.8 s to 2.6 s** after the upgrade to tokio 1.44 on Tuesday [1,4].

- **Cause:** the HTTP client drops idle connections after 30 s, so most turns pay for a new TLS handshake [2,4].
- **Not the cause:** memory notes show the same model and provider all week [3].
- **Fix:** raise \`pool_idle_timeout\` to 90 s in \`http.rs\` and keep HTTP/2 pings on [2,5].

The chart below shows p95 for the last 14 days, with the jump on Tuesday. Want me to open a pull request with the fix?`,
    chart: {
      label: "Turn latency p95, last 14 days",
      labels: Array.from({ length: 14 }, (_, index) => `Oct ${7 + index}`),
      values: [
        1790, 1820, 1760, 1810, 1840, 1780, 1800, 1830, 2540, 2610, 2580, 2650,
        2590, 2620,
      ],
      metrics: [
        { label: "p95 before", value: "1.8 s" },
        { label: "p95 now", value: "2.6 s", detail: "+44%" },
        { label: "Since", value: "Tue, Oct 15", detail: "tokio 1.44" },
      ],
    },
    sources: [
      {
        name: "github.com",
        icon: "side",
        title: "tokio 1.44.0 release notes",
        detail: "github.com/tokio-rs/tokio/releases",
      },
      {
        name: "docs.rs",
        icon: "side",
        title: "reqwest ClientBuilder – pool_idle_timeout",
        detail: "docs.rs/reqwest",
      },
      {
        name: "MEMORY.md",
        icon: "list",
        title: "Provider notes for this week",
        detail: "memory/daily",
      },
      {
        name: "http.rs",
        title: "Provider HTTP client setup",
        detail: "crates/providers/src/http.rs",
      },
      {
        name: "rfc9113",
        icon: "side",
        title: "RFC 9113 – HTTP/2 PING frames",
        detail: "rfc-editor.org",
      },
    ],
  },
  changes: {
    label: "Changes",
    question: {
      id: "ui-kit-user-4",
      role: "user",
      content:
        "Fix issue #412: document the journal lock with a diagram and open a pull request.",
      created_at: `${chatDay}18:05:00`,
    },
    spans: changeSpans,
    end: 9200,
    traceId: "tr_4b7e0c92d1f8",
    answer: `**Opened pull request #418**, Document the journal lock.

- \`docs/recovery-guide.md\`: the recovery steps now take and release the journal lock around the replay.
- \`journal-lock.png\`: a diagram of the four steps, linked from the guide.
- \`docs/changelog.d/journal-lock.md\`: a changelog entry.

Want me to ask Linh to review it?`,
  },
  "times out": {
    label: "Times out",
    question: {
      id: "ui-kit-user-2",
      role: "user",
      content: "Run the recovery tests and tell me what fails.",
      created_at: `${chatDay}17:40:00`,
    },
    spans: scenarioSpans,
    end: scenarioEnd,
    traceId: "tr_5f9be2a017c4",
    failure: "The command timed out after 6 s.",
  },
} satisfies Record<string, ThinkingStory>;
export type ThinkingOutcome = keyof typeof thinkingStories;
export const thinkingOutcomes = Object.keys(
  thinkingStories,
) as ThinkingOutcome[];
export const answerSourceMs = 250;
export const answerWordMs = 45;

export function storyTimes(story: ThinkingStory) {
  const answerStart = story.end + (story.sources?.length ?? 0) * answerSourceMs;
  return {
    answerStart,
    end: story.answer
      ? answerStart + answerLength(story.answer) * answerWordMs
      : story.end,
  };
}
