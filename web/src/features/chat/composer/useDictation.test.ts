import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
GlobalRegistrator.register({ url: "http://localhost:3000/" });
afterAll(() => GlobalRegistrator.unregister());
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
const { act, createElement, useEffect } = await import("react");
const { createRoot } = await import("react-dom/client");
const { useDictation } = await import("./useDictation");
let current!: ReturnType<typeof useDictation>;
let transcripts: string[] = [];
function Probe() {
  const hook = useDictation((text) => transcripts.push(text));
  useEffect(() => {
    current = hook;
  });
  return null;
}
class Track {
  kind = "audio";
  stopped = false;
  onended: (() => void) | null = null;
  stop() {
    this.stopped = true;
  }
}
class Stream {
  track = new Track();
  getTracks() {
    return [this.track];
  }
  getAudioTracks() {
    return [this.track];
  }
}
class Peer {
  static last: Peer;
  iceGatheringState = "complete";
  connectionState = "new";
  localDescription = { sdp: "offer" };
  onconnectionstatechange: (() => void) | null = null;
  ontrack = null;
  closed = false;
  channel = {
    readyState: "open",
    sent: [] as string[],
    send: (s: string) => this.channel.sent.push(s),
  };
  constructor() {
    Peer.last = this;
  }
  addTrack() {}
  createDataChannel() {
    return this.channel;
  }
  async createOffer() {
    return { type: "offer", sdp: "offer" };
  }
  async setLocalDescription() {}
  async setRemoteDescription() {}
  getSenders() {
    return [{ track: { kind: "audio" }, replaceTrack: async () => {} }];
  }
  close() {
    this.closed = true;
  }
}
class Socket {
  static OPEN = 1;
  static last: Socket;
  readyState = 0;
  sent: string[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  onclose: (() => void) | null = null;
  constructor(
    readonly url: string,
    readonly protocols: string[],
  ) {
    Socket.last = this;
  }
  send(value: string) {
    this.sent.push(value);
  }
  close() {
    this.readyState = 3;
  }
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
  message(value: unknown) {
    this.onmessage?.({ data: JSON.stringify(value) });
  }
}
class Audio {
  createMediaStreamDestination() {
    return { stream: new Stream() };
  }
  createConstantSource() {
    return { offset: { value: 0 }, connect() {}, start() {} };
  }
  async resume() {}
  async close() {}
}
Object.assign(globalThis, {
  RTCPeerConnection: Peer,
  WebSocket: Socket,
  AudioContext: Audio,
});
let captured: Stream;
Object.defineProperty(navigator, "mediaDevices", {
  configurable: true,
  value: {
    getUserMedia: async () => {
      captured = new Stream();
      return captured;
    },
  },
});
async function mount() {
  transcripts = [];
  const root = createRoot(document.createElement("div"));
  await act(async () => root.render(createElement(Probe)));
  return () => act(async () => root.unmount());
}
test("streams replacement transcripts and flushes before finishing", async () => {
  localStorage.setItem("rushdino.browser-session", "fixture-session");
  const unmount = await mount();
  await act(async () => current.start());
  expect(Socket.last.url).toBe("ws://localhost:3000/api/ws/dictation");
  expect(Socket.last.protocols).toEqual(["rushdino-session.fixture-session"]);
  localStorage.removeItem("rushdino.browser-session");
  await act(async () => Socket.last.open());
  expect(JSON.parse(Socket.last.sent[0])).toEqual({
    type: "start",
    sdp: "offer",
  });
  await act(async () => Socket.last.message({ type: "answer", sdp: "answer" }));
  await act(async () => {
    Peer.last.connectionState = "connected";
    Peer.last.onconnectionstatechange?.();
  });
  expect(current.phase).toBe("listening");
  await act(async () =>
    Socket.last.message({ type: "transcript", text: "hello", is_final: false }),
  );
  await act(async () =>
    Socket.last.message({
      type: "transcript",
      text: "hello world",
      is_final: true,
    }),
  );
  expect(transcripts).toEqual(["hello", "hello world"]);
  await act(async () => current.stop());
  expect(captured.track.stopped).toBe(true);
  expect(Peer.last.channel.sent.map((s) => JSON.parse(s))).toEqual([
    { type: "session.close" },
  ]);
  expect(JSON.parse(Socket.last.sent[1])).toEqual({ type: "finish" });
  await act(async () => Socket.last.message({ type: "finished" }));
  expect(current.phase).toBe("idle");
  expect(Peer.last.closed).toBe(true);
  await unmount();
});
test("cancelling pending permission stops the late stream", async () => {
  const unmount = await mount();
  let resolve!: (stream: Stream) => void;
  const devices = navigator.mediaDevices as unknown as {
    getUserMedia: () => Promise<Stream>;
  };
  const original = devices.getUserMedia;
  devices.getUserMedia = () =>
    new Promise((r) => {
      resolve = r;
    });
  await act(async () => {
    void current.start();
  });
  await act(async () => current.cancel());
  const stream = new Stream();
  await act(async () => resolve(stream));
  expect(stream.track.stopped).toBe(true);
  expect(current.phase).toBe("idle");
  devices.getUserMedia = original;
  await unmount();
});
test("invalid server events end the session without injecting a transcript", async () => {
  const unmount = await mount();
  await act(async () => current.start());
  await act(async () => Socket.last.open());
  await act(async () =>
    Socket.last.message({ type: "transcript", text: { unexpected: true } }),
  );
  expect(current.phase).toBe("idle");
  expect(current.error).toBeTruthy();
  expect(transcripts).toEqual([]);
  expect(captured.track.stopped).toBe(true);
  await unmount();
});

test("shows the service error and releases the microphone for retry", async () => {
  const unmount = await mount();
  await act(async () => current.start());
  await act(async () => Socket.last.open());
  await act(async () =>
    Socket.last.message({
      type: "error",
      message:
        "Dictation is already in use. Stop the other recording and try again.",
    }),
  );
  expect(current.error).toBe(
    "Dictation is already in use. Stop the other recording and try again.",
  );
  expect(current.phase).toBe("idle");
  expect(captured.track.stopped).toBe(true);
  await act(async () => current.start());
  expect(current.phase).toBe("connecting");
  expect(current.error).toBeNull();
  await unmount();
});

test("reports a silent recording without changing the draft and allows retry", async () => {
  const unmount = await mount();
  await act(async () => current.start());
  await act(async () => Socket.last.open());
  await act(async () =>
    Socket.last.message({ type: "transcript", text: "  ", is_final: false }),
  );
  await act(async () => current.stop());
  await act(async () => Socket.last.message({ type: "finished" }));
  expect(current.phase).toBe("idle");
  expect(current.error).toContain("No speech");
  expect(transcripts).toEqual([]);
  expect(captured.track.stopped).toBe(true);
  await act(async () => current.start());
  expect(current.phase).toBe("connecting");
  expect(current.error).toBeNull();
  await unmount();
});

test("the session deadline flushes and receives the final transcript before closing", async () => {
  const unmount = await mount();
  const realSetTimeout = globalThis.setTimeout;
  let deadline: (() => void) | undefined;
  globalThis.setTimeout = ((
    handler: TimerHandler,
    delay?: number,
    ...args: unknown[]
  ) => {
    if (delay === 285000 && typeof handler === "function") {
      deadline = () => handler(...args);
      return realSetTimeout(() => {}, 0);
    }
    return realSetTimeout(
      handler as (...args: unknown[]) => void,
      delay,
      ...args,
    );
  }) as typeof setTimeout;
  try {
    await act(async () => current.start());
    await act(async () => Socket.last.open());
    await act(async () => {
      Peer.last.connectionState = "connected";
      Peer.last.onconnectionstatechange?.();
    });
    expect(deadline).toBeDefined();
    await act(async () => {
      deadline?.();
      await new Promise((resolve) => realSetTimeout(resolve, 650));
    });
    expect(current.phase).toBe("finalizing");
    expect(Peer.last.channel.sent.map((s) => JSON.parse(s))).toEqual([
      { type: "session.close" },
    ]);
    expect(JSON.parse(Socket.last.sent[1])).toEqual({ type: "finish" });
    await act(async () =>
      Socket.last.message({
        type: "transcript",
        text: "final words",
        is_final: true,
      }),
    );
    await act(async () => Socket.last.message({ type: "finished" }));
    expect(transcripts).toEqual(["final words"]);
    expect(current.phase).toBe("idle");
    expect(current.error).toBeNull();
  } finally {
    globalThis.setTimeout = realSetTimeout;
    await unmount();
  }
});
