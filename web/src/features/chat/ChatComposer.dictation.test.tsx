import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, mock, test } from "bun:test";
GlobalRegistrator.register();
const realFetch = globalThis.fetch;
const { act, useState } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter } = await import("react-router-dom");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
const realUseDictation = (await import("./useDictation")).useDictation;
type Phase = "idle" | "listening" | "finalizing";
let emit!: (text: string) => void;
let changePhase!: (phase: Phase) => void;
let changeError!: (error: string | null) => void;
let starts = 0,
  stops = 0;
mock.module("./useDictation", () => ({
  useDictation: (onTranscript: (text: string) => void) => {
    const [phase, setPhase] = useState<Phase>("idle");
    const [error, setError] = useState<string | null>(null);
    emit = onTranscript;
    changePhase = setPhase;
    changeError = setError;
    return {
      phase,
      error,
      start: () => {
        starts++;
        setPhase("listening");
      },
      stop: () => {
        stops++;
        setPhase("finalizing");
      },
      cancel: () => setPhase("idle"),
    };
  },
}));
const { ChatComposer } = await import("./ChatComposer");
afterAll(() => {
  mock.module("./useDictation", () => ({ useDictation: realUseDictation }));
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});
async function waitFor(check: () => boolean) {
  for (let i = 0; i < 100; i++) {
    if (check()) return;
    await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
  }
  throw new Error("Timed out waiting for composer state");
}
async function setup(available: boolean, reason: string | null = null) {
  sessionStorage.clear();
  sessionStorage.setItem(
    "rushdino-web-draft-v2",
    JSON.stringify({
      version: 2,
      text: "Before OLD after",
      selectedSkills: [],
    }),
  );
  starts = 0;
  stops = 0;
  const requests: string[] = [],
    sent: unknown[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    requests.push(String(input));
    return new Response(JSON.stringify({ available, reason }), { status: 200 });
  }) as typeof fetch;
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const chat = {
    profiles: {
      data: [{ id: "profile", name: "Profile" }],
      isPending: false,
      isError: false,
      error: null,
    },
    config: {
      data: {
        chat_model_choice: { profile_id: "profile", model: "model" },
        agent: {},
      },
      isPending: false,
      isError: false,
      error: null,
    },
    saveModelChoice: { isPending: false, error: null },
    submit: {
      isPending: false,
      mutateAsync: async (body: unknown) => {
        sent.push(body);
      },
    },
    abort: { isPending: false, error: null },
  } as unknown as React.ComponentProps<typeof ChatComposer>["chat"];
  await act(async () =>
    root.render(
      <MemoryRouter>
        <QueryClientProvider client={client}>
          <ChatComposer
            chat={chat}
            activeRun={undefined}
            connectionLost={false}
            reconnecting={false}
            onReconnect={() => {}}
            awaitingMessage={false}
            runError={null}
            onSend={() => {}}
          />
        </QueryClientProvider>
      </MemoryRouter>,
    ),
  );
  const button = (label: string) =>
    host.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!;
  const textarea = host.querySelector<HTMLTextAreaElement>(
    'textarea[aria-label="Message RushDino"]',
  )!;
  return {
    host,
    requests,
    sent,
    textarea,
    button,
    cleanup: async () => {
      await act(async () => root.unmount());
      client.clear();
      host.remove();
    },
  };
}
test("checks capability on demand and shows unavailable reason", async () => {
  const app = await setup(false, "Configure a transcription provider first");
  try {
    expect(app.requests).toEqual([]);
    await act(async () => app.button("Start dictation").click());
    await waitFor(
      () =>
        app.host.textContent?.includes(
          "Configure a transcription provider first",
        ) === true,
    );
    expect(app.requests).toEqual(["/api/dictation/capabilities"]);
    expect(starts).toBe(0);
    expect(app.textarea.value).toBe("Before OLD after");
  } finally {
    await app.cleanup();
  }
});
test("replaces selection with final dictation and protects against premature send", async () => {
  const app = await setup(true);
  try {
    app.textarea.focus();
    app.textarea.setSelectionRange(7, 10);
    await act(async () => app.button("Start dictation").click());
    await waitFor(() => starts === 1);
    expect(app.requests).toEqual(["/api/dictation/capabilities"]);
    expect(app.textarea.readOnly).toBe(true);
    const waveform = app.host.querySelector(
      '[aria-label="Recording microphone audio"]',
    );
    expect(waveform).not.toBeNull();
    expect(waveform?.closest('[data-variant="composer"]')).not.toBeNull();
    expect(app.host.textContent).not.toContain("Listening…");
    await act(async () => emit("hello"));
    expect(app.textarea.value).toBe("Before hello after");
    await act(async () => app.button("Stop dictation").click());
    expect(stops).toBe(1);
    expect(
      app.host.querySelector('[aria-label="Recording microphone audio"]'),
    ).toBeNull();
    expect(app.host.textContent).toContain("Finishing dictation…");
    expect(app.textarea.readOnly).toBe(true);
    await act(async () =>
      app.textarea.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
      ),
    );
    expect(app.sent).toEqual([]);
    await act(async () => emit("hello world"));
    await act(async () => changePhase("idle"));
    expect(app.textarea.value).toBe("Before hello world after");
    expect(app.textarea.readOnly).toBe(false);
    await act(async () => app.button("Send message").click());
    expect(app.sent).toHaveLength(1);
    expect((app.sent[0] as { message: string }).message).toBe(
      "Before hello world after",
    );
  } finally {
    await app.cleanup();
  }
});
test("shows dictation errors without losing the draft", async () => {
  const app = await setup(true);
  try {
    await act(async () => app.button("Start dictation").click());
    await waitFor(() => starts === 1);
    await act(async () => {
      changeError("Microphone permission denied");
      changePhase("idle");
    });
    expect(app.host.textContent).toContain("Microphone permission denied");
    expect(
      app.host
        .querySelector('[role="alert"]')
        ?.closest('[data-variant="composer"]'),
    ).not.toBeNull();
    await act(async () => app.button("Dismiss dictation message").click());
    expect(app.host.textContent).not.toContain("Microphone permission denied");
    expect(app.textarea.value).toBe("Before OLD after");
  } finally {
    await app.cleanup();
  }
});
