import assert from "node:assert/strict";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";

const STUDIO = "web-smoke-notes";

// The app writes every bridge outcome to #log as JSON so the smoke can read
// it from the sandboxed frame without trusting the host page.
const APP = `
const studio = window.rushdino.studio;
const log = (entry) => {
  const line = document.createElement("li");
  line.textContent = JSON.stringify(entry);
  document.getElementById("log").append(line);
};
const notes = [];
studio.actions.handle("addNote", async ({ text }) => {
  notes.push(text);
  await studio.storage.set("notes", notes);
  await studio.state.publish({ notes: notes.length, last: text });
  log({ action: "addNote", text });
  return { count: notes.length };
});
studio.agent.onMessage((message) => log({ agentMessage: message.content }));
document.getElementById("ask").addEventListener("click", async () => {
  log({ sent: await studio.agent.send("web-smoke-studio-from-app") });
});
(async () => {
  const ready = await studio.ready();
  log({ ready });
  await studio.storage.set("greeting", { text: "hello" });
  log({ got: await studio.storage.get("greeting") });
  log({ listed: await studio.storage.list() });
  await studio.state.publish({ notes: 0 });
  log({ published: true });
  try {
    await studio.storage.set("../escape", 1);
    log({ escaped: true });
  } catch (error) {
    log({ refusedKey: error.message });
  }
  if (!ready.projectId) {
    try {
      log({ unboundFiles: await studio.files.list() });
    } catch (error) {
      log({ refusedUnbound: error.message });
    }
    return;
  }
  log({ fileWritten: await studio.files.write("smoke/notes.md", "# Smoke notes\\n") });
  log({ fileRead: await studio.files.read("smoke/notes.md") });
  log({ fileList: await studio.files.list() });
  for (const [label, write] of [
    ["refusedStale", () => studio.files.write("smoke/notes.md", "x", { baseDigest: "0".repeat(64) })],
    ["refusedLarge", () => studio.files.write("smoke/big.md", "x".repeat(1024 * 1024 + 1))],
  ]) {
    try {
      await write();
      log({ [label]: false });
    } catch (error) {
      log({ [label]: error.message });
    }
  }
  for (const [label, path] of [["refusedUpload", "uploads/forged.txt"], ["refusedPath", "../escape.md"]]) {
    try {
      await studio.files.write(path, "x");
      log({ [label]: false });
    } catch (error) {
      log({ [label]: error.message });
    }
  }
})().catch((error) => log({ error: error.message }));
`;

const BUNDLE = {
  files: {
    "studio.json": JSON.stringify({
      schema: 1,
      name: "Smoke notes",
      entry: "index.html",
      permissions: {
        network: [],
        storage: true,
        agent: true,
        projectFiles: "readwrite",
      },
      actions: [
        {
          name: "addNote",
          description: "Add a note to the board",
          input: {
            type: "object",
            properties: { text: { type: "string" } },
            required: ["text"],
          },
        },
      ],
    }),
    "index.html":
      '<!doctype html><meta charset="utf-8"><title>Smoke notes</title>' +
      '<h1>Smoke notes</h1><button id="ask">Ask agent</button><ol id="log"></ol>' +
      '<script src="rushdino-bridge.js"></script><script src="app.js"></script>',
    "app.js": APP,
  },
};

export async function smokeStudios({
  base,
  output,
  send,
  evaluate,
  wait,
  click,
  input,
  screenshot,
  pass,
}) {
  const api = (path, init) =>
    evaluate(
      `(async () => { const response = await fetch(${JSON.stringify(path)}, ${JSON.stringify(
        init ?? {},
      )}); return { status: response.status, body: await response.json().catch(() => null) }; })()`,
    );
  const post = (path, body, method = "POST") =>
    api(path, {
      method,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });

  // The sandboxed frame runs out of process: attach to its own target.
  let frameSession;
  let frameTarget;
  const retired = new Set();
  const inFrame = async (expression) => {
    if (!frameSession) {
      const { targetInfos } = await send("Target.getTargets");
      const target = targetInfos.find(
        (info) =>
          info.type === "iframe" &&
          info.url.includes(`/${STUDIO}/`) &&
          !retired.has(info.targetId),
      );
      if (!target) return undefined;
      frameTarget = target.targetId;
      frameSession = (
        await send("Target.attachToTarget", {
          targetId: target.targetId,
          flatten: true,
        })
      ).sessionId;
    }
    try {
      const result = await send(
        "Runtime.evaluate",
        { expression, returnByValue: true },
        frameSession,
      );
      return result.result.value;
    } catch {
      frameSession = undefined;
      return undefined;
    }
  };
  /** The frame reloads into another session: attach to its new target. */
  const reattachFrame = () => {
    retired.add(frameTarget);
    frameSession = undefined;
  };
  const frameLog = async () =>
    (await inFrame(
      `[...document.querySelectorAll('#log li')].map((line) => JSON.parse(line.textContent))`,
    )) ?? [];
  const waitLog = async (predicate, label, timeout = 20000) => {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      const entries = await frameLog();
      const found = entries.find(predicate);
      if (found) return found;
      await new Promise((done) => setTimeout(done, 200));
    }
    throw new Error(
      `Timed out: ${label}; log: ${JSON.stringify(await frameLog())}`,
    );
  };

  await send("Page.navigate", { url: base + "/#/studios" });
  await wait("document.readyState === 'complete'", "app shell");
  const published = await post(`/api/studios/${STUDIO}/revisions`, BUNDLE);
  assert.equal(published.status, 200, JSON.stringify(published.body));
  assert.equal(
    published.body.status,
    "awaiting_approval",
    "Bridge permissions wait",
  );
  const blocked = await api(`/api/studios/${STUDIO}/storage?revision=1`);
  assert.notEqual(blocked.status, 200, "Pending revisions reach no storage");

  await send("Page.navigate", { url: `${base}/#/studios/${STUDIO}` });
  await wait(
    `document.body.innerText.includes('Approve') && document.body.innerText.includes('Keep its own data') && document.body.innerText.includes('Send messages to the agents') && document.body.innerText.includes("Read and write the files of its session's Project")`,
    "approval card lists bridge permissions",
  );
  await screenshot("studio-bridge-approval");
  await click("Approve");
  await wait(
    `!!document.querySelector('iframe.studio-frame')`,
    "approved revision runs",
  );
  pass("Bridge permissions wait for the operator, then the Studio runs");

  const ready = await waitLog((entry) => entry.ready, "bridge.ready");
  assert.equal(ready.ready.studio, STUDIO);
  assert.equal(ready.ready.revision, 1);
  assert.deepEqual(ready.ready.actions, ["addNote"]);
  assert.equal(ready.ready.permissions.storage, true);
  const got = await waitLog((entry) => "got" in entry, "storage.get");
  assert.deepEqual(got.got, { text: "hello" });
  const listed = await waitLog((entry) => entry.listed, "storage.list");
  assert.deepEqual(
    listed.listed.map((entry) => entry.key),
    ["greeting"],
  );
  const refused = await waitLog(
    (entry) => entry.refusedKey,
    "path-like keys are refused",
  );
  assert.match(refused.refusedKey, /Storage key/);
  const stored = await api(
    `/api/studios/${STUDIO}/storage/greeting?revision=1`,
  );
  assert.deepEqual(stored.body.value, { text: "hello" });
  await waitLog((entry) => entry.published, "state.publish");
  pass("Storage round-trips through the sandboxed frame and refuses paths");
  const unbound = await waitLog(
    (entry) => entry.refusedUnbound || entry.unboundFiles,
    "files.* in a session without a Project",
  );
  assert.match(unbound.refusedUnbound ?? "", /no Project/);
  pass("files.* are refused in a session bound to no Project");

  // A message from anything but the frame is ignored, even if well formed.
  await evaluate(
    `window.postMessage({ rushdinoStudio: 1, id: 1000, method: "storage.set", params: { key: "forged", value: 1 } }, "*")`,
  );
  await new Promise((done) => setTimeout(done, 500));
  const forged = await api(`/api/studios/${STUDIO}/storage/forged?revision=1`);
  assert.equal(
    forged.body?.value ?? null,
    null,
    "Forged messages write nothing",
  );
  pass("Messages not from the Studio frame are ignored");

  // The agent uses the app's declared action through studio_action.
  await input(
    'textarea[aria-label="Message the studio session"]',
    "web-smoke-studio-action",
  );
  await click("Send");
  const action = await waitLog(
    (entry) => entry.action === "addNote",
    "agent action reaches the app",
    30000,
  );
  assert.equal(action.text, "from the smoke agent");
  await wait(
    `document.querySelector('.studio-session-messages')?.innerText.includes('"count":1')`,
    "action result returns to the agent",
    30000,
  );
  const notes = await api(`/api/studios/${STUDIO}/storage/notes?revision=1`);
  assert.deepEqual(notes.body.value, ["from the smoke agent"]);
  await wait(
    `document.body.innerText.includes('1 handled')`,
    "panel counts handled actions",
  );
  await screenshot("studio-bridge-action");
  pass("studio_action calls the app's handler and returns its result");

  // The app sends a message into its session and hears the agent's reply.
  await inFrame(`document.getElementById('ask').click()`);
  const sent = await waitLog((entry) => entry.sent, "agent.send admits a run");
  assert.ok(sent.sent.runId, "agent.send returns the run id");
  await waitLog(
    (entry) => entry.agentMessage === "Local web smoke reply.",
    "agent reply reaches the app",
    30000,
  );
  await wait(
    `document.querySelector('.studio-session-messages')?.innerText.includes('web-smoke-studio-from-app')`,
    "app message shows in the session",
  );
  assert.ok(
    (await frameLog()).every((entry) => entry.agentMessage !== ""),
    "Only agent messages with text reach the app",
  );
  await screenshot("studio-bridge-session");
  pass("agent.send runs in the Studio session and replies reach the app");

  // A question an agent asks in the session is answered right there.
  await input(
    'textarea[aria-label="Message the studio session"]',
    "web-smoke-question in the studio",
  );
  await click("Send");
  await wait(
    `document.querySelector('.studio-session-messages')?.innerText.includes('Which smoke option?')`,
    "agent question shows in the Studio session",
    30000,
  );
  await screenshot("studio-bridge-question");
  await click("Cancel");
  await wait(
    `!document.querySelector('.studio-session-messages')?.innerText.includes('Which smoke option?')`,
    "answered question leaves the session",
    30000,
  );
  pass("Questions from a Studio session's agents are answered in its panel");

  // The app reloads itself: its new document restarts the bridge and the
  // next agent action reaches it.
  await inFrame("location.reload()");
  await waitLog((entry) => entry.published, "bridge restarts after reload");
  await input(
    'textarea[aria-label="Message the studio session"]',
    "web-smoke-studio-action after reload",
  );
  await click("Send");
  await waitLog(
    (entry) => entry.action === "addNote",
    "action reaches the reloaded app",
    30000,
  );
  await wait(
    `document.body.innerText.includes('2 handled')`,
    "the reloaded app answered",
    30000,
  );
  pass("A reloaded Studio restarts its bridge and keeps serving actions");

  // Bound to a Project, the reloaded app reaches that Project's managed files.
  const project = await post("/api/projects", { name: "Studio smoke album" });
  assert.equal(project.status, 201, JSON.stringify(project.body));
  const projectId = project.body.id;
  reattachFrame();
  await send("Page.navigate", {
    url: `${base}/#/studios/${STUDIO}?project=${encodeURIComponent(projectId)}`,
  });
  const bound = await waitLog(
    (entry) => entry.ready?.projectId === projectId,
    "the frame reloads into the Project session",
  );
  assert.equal(bound.ready.permissions.projectFiles, "readwrite");
  const written = await waitLog((entry) => entry.fileWritten, "files.write");
  assert.equal(written.fileWritten.path, "smoke/notes.md");
  assert.equal(written.fileWritten.created, true);
  const read = await waitLog((entry) => entry.fileRead, "files.read");
  assert.equal(read.fileRead.content, "# Smoke notes\n");
  assert.equal(read.fileRead.digest, written.fileWritten.digest);
  const fileList = await waitLog((entry) => entry.fileList, "files.list");
  assert.deepEqual(
    fileList.fileList.entries.map((entry) => entry.path),
    ["smoke/notes.md"],
  );
  const stale = await waitLog(
    (entry) => "refusedStale" in entry,
    "a stale baseDigest is refused",
  );
  assert.match(String(stale.refusedStale), /changed since it was read/);
  const large = await waitLog(
    (entry) => "refusedLarge" in entry,
    "an oversized write gets a reply",
  );
  assert.match(String(large.refusedLarge), /at most/);
  const upload = await waitLog(
    (entry) => "refusedUpload" in entry,
    "uploads are read-only",
  );
  assert.match(String(upload.refusedUpload), /read-only/);
  const escape = await waitLog(
    (entry) => "refusedPath" in entry,
    "paths stay inside the managed folder",
  );
  assert.match(String(escape.refusedPath), /Project file path/);
  if (process.env.RUSHDINO_HOME)
    assert.equal(
      await readFile(
        join(
          process.env.RUSHDINO_HOME,
          "projects",
          projectId,
          "library",
          "smoke",
          "notes.md",
        ),
        "utf8",
      ),
      "# Smoke notes\n",
    );
  await screenshot("studio-bridge-project-files");
  pass("files.* read and write the bound Project's managed folder only");

  const sessions = await post(`/api/studios/${STUDIO}/sessions`, {});
  const conversation = await api(
    `/api/conversations/${encodeURIComponent(sessions.body.conversationId)}`,
  );
  assert.deepEqual(sessions.body.state, {
    notes: 1,
    last: "from the smoke agent",
  });
  await writeFile(
    join(output, "studio-bridge.json"),
    JSON.stringify(
      {
        session: sessions.body,
        projectId,
        frameLog: await frameLog(),
        messages: (conversation.body?.messages ?? []).map((message) => ({
          role: message.role,
          content: message.content,
        })),
      },
      null,
      2,
    ),
  );
  pass("Published state is stored on the Studio session");
}
