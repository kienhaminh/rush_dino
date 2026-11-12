import { afterEach, beforeEach, expect, test } from "bun:test";
import {
  cp,
  mkdir,
  mkdtemp,
  readFile,
  rm,
  symlink,
  writeFile,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const webRoot = fileURLToPath(new URL("../", import.meta.url));
let root;
let web;

beforeEach(async () => {
  root = await mkdtemp(path.join(tmpdir(), "web build scope "));
  web = path.join(root, "web");
  await mkdir(path.join(web, "scripts"), { recursive: true });
  await mkdir(path.join(web, "src/features/intelligent-ui"), {
    recursive: true,
  });
  await mkdir(path.join(root, "crates/agent/prompts"), { recursive: true });
  await symlink(
    path.join(webRoot, "node_modules"),
    path.join(web, "node_modules"),
  );
  await cp(
    path.join(webRoot, "src/features/intelligent-ui/registry.ts"),
    path.join(web, "src/features/intelligent-ui/registry.ts"),
  );
});

afterEach(async () => {
  await rm(root, { recursive: true, force: true });
});

async function run(script, ...args) {
  await cp(
    path.join(webRoot, "scripts", script),
    path.join(web, "scripts", script),
  );
  const child = Bun.spawn(
    [process.execPath, "run", `scripts/${script}`, ...args],
    {
      cwd: web,
      stdout: "pipe",
      stderr: "pipe",
    },
  );
  const [stdout, stderr, code] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
    child.exited,
  ]);
  return { code, stdout, stderr };
}

test("panel build preserves a stale tracked prompt and existing output until explicitly regenerated", async () => {
  const prompt = path.join(root, "crates/agent/prompts/openui-prompt.txt");
  const sentinel = path.join(web, "dist-panel/operator.txt");
  const panel = path.join(web, "src/features/intelligent-ui");
  await writeFile(path.join(web, "vite.config.ts"), "export default {};\n");
  await writeFile(
    path.join(panel, "worker.ts"),
    "self.postMessage('ready');\n",
  );
  await writeFile(
    path.join(panel, "panel.tsx"),
    'import "./panel.css"; document.body.textContent = "fixture";\n',
  );
  await writeFile(path.join(panel, "panel.css"), "body { margin: 0; }\n");
  await writeFile(prompt, "unfinished operator prompt\n");
  await mkdir(path.dirname(sentinel));
  await writeFile(sentinel, "previous bundle\n");
  const refused = await run("build-panel.mjs");
  expect(refused.code).not.toBe(0);
  expect(refused.stderr).toContain("--write-prompt");
  expect(await readFile(prompt, "utf8")).toBe("unfinished operator prompt\n");
  expect(await readFile(sentinel, "utf8")).toBe("previous bundle\n");
  const generated = await run("build-panel.mjs", "--write-prompt");
  expect(generated.code).toBe(0);
  const generatedPrompt = await readFile(prompt, "utf8");
  expect(generatedPrompt).toContain("TaskOverview");
  expect(await readFile(sentinel, "utf8")).toBe("previous bundle\n");
  const built = await run("build-panel.mjs");
  expect(built.code).toBe(0);
  expect(await readFile(prompt, "utf8")).toBe(generatedPrompt);
  expect(
    JSON.parse(
      await readFile(path.join(web, "public/openui/manifest.json"), "utf8"),
    ),
  ).toMatchObject({ entry: "panel.html" });
});
