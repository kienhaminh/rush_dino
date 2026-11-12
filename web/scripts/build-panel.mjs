import {
  cp,
  mkdir,
  readdir,
  readFile,
  rm,
  stat,
  writeFile,
} from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "vite";
import { createPanelPrompt } from "../src/features/intelligent-ui/registry.ts";

const webRoot = fileURLToPath(new URL("../", import.meta.url));
const repositoryRoot = fileURLToPath(new URL("../../", import.meta.url));
const panelSource = path.join(webRoot, "src/features/intelligent-ui");
const output = path.join(webRoot, "dist-panel");
const publicOutput = path.join(webRoot, "public/openui");

const args = process.argv.slice(2);
if (args.length > 1 || (args.length === 1 && args[0] !== "--write-prompt"))
  throw new Error("Usage: bun run scripts/build-panel.mjs [--write-prompt]");
const promptPath = path.join(
  repositoryRoot,
  "crates/agent/prompts/openui-prompt.txt",
);
const prompt = createPanelPrompt();
if (args[0] === "--write-prompt") {
  await writeFile(promptPath, prompt, "utf8");
  console.log(`Prompt artifact: ${promptPath}`);
  process.exit(0);
}
if (
  (await readFile(promptPath, "utf8").catch((error) => {
    if (error.code === "ENOENT") return null;
    throw error;
  })) !== prompt
)
  throw new Error(
    "OpenUI prompt is stale or missing. Preserve existing edits, then explicitly regenerate with bun run build:panel --write-prompt and review the diff.",
  );

const workerBuild = await Bun.build({
  entrypoints: [path.join(panelSource, "worker.ts")],
  target: "browser",
  format: "iife",
  minify: true,
  define: {
    "process.env.NODE_ENV": '"production"',
  },
});
if (!workerBuild.success) throw new Error(workerBuild.logs.join("\n"));
const validationWorker = await workerBuild.outputs[0].text();

await rm(output, { recursive: true, force: true });
await build({
  configFile: path.join(webRoot, "vite.config.ts"),
  root: webRoot,
  publicDir: false,
  base: "./",
  define: {
    __VALIDATION_WORKER__: JSON.stringify(validationWorker),
    "process.env.NODE_ENV": '"production"',
    "process.env.OPENUI_TELEMETRY_DISABLED": '"1"',
  },
  build: {
    outDir: output,
    emptyOutDir: true,
    cssCodeSplit: false,
    rolldownOptions: {
      input: path.join(panelSource, "panel.tsx"),
      output: {
        codeSplitting: false,
        entryFileNames: "assets/panel.js",
        assetFileNames: "assets/[name][extname]",
      },
    },
  },
});

const assets = await readdir(path.join(output, "assets"));
const javascript = assets.find((name) => name === "panel.js");
const stylesheet = assets.find((name) => name.endsWith(".css"));
if (!javascript || !stylesheet)
  throw new Error("Panel bundle did not emit its JavaScript and stylesheet");

const csp = [
  "default-src 'none'",
  "script-src 'self'",
  "style-src 'self' 'unsafe-inline'",
  "worker-src blob:",
  "img-src 'self' data:",
  "connect-src 'none'",
  "frame-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
].join("; ");
const html = `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="${csp}"><title>RushDino interactive panel</title><link rel="icon" href="data:,"><link rel="stylesheet" href="./assets/${stylesheet}"></head><body><div id="root"></div><script src="./assets/${javascript}"></script></body></html>`;
await writeFile(path.join(output, "panel.html"), html);
await writeFile(
  path.join(output, "manifest.json"),
  JSON.stringify(
    {
      version: 1,
      libraryId: "rushdino",
      libraryVersion: "1",
      entry: "panel.html",
      assets: await Promise.all(
        assets.map(async (name) => ({
          name: `assets/${name}`,
          bytes: (await stat(path.join(output, "assets", name))).size,
        })),
      ),
    },
    null,
    2,
  ),
);

await rm(publicOutput, { recursive: true, force: true });
await mkdir(path.dirname(publicOutput), { recursive: true });
await cp(output, publicOutput, { recursive: true });

const generatedHtml = await readFile(path.join(output, "panel.html"), "utf8");
if (
  !generatedHtml.includes("connect-src 'none'") ||
  !generatedHtml.includes("worker-src blob:")
)
  throw new Error("Panel document policy is incomplete");
console.log(`Shared OpenUI panel: ${output}/panel.html`);
console.log(`Web asset: ${publicOutput}/panel.html`);
console.log(`Prompt artifact: ${promptPath}`);
