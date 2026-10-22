import {
  copyFile,
  mkdir,
  readFile,
  readdir,
  stat,
  writeFile,
} from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { build } from "vite";

const root = fileURLToPath(new URL("..", import.meta.url));
const out = path.join(root, "dist-openui");
const source = path.join(root, "src/features/intelligent-ui/prototype");
await mkdir(out, { recursive: true });
const worker = await Bun.build({
  entrypoints: [path.join(source, "worker.ts")],
  target: "browser",
  format: "iife",
  minify: true,
});
if (!worker.success) throw new Error(worker.logs.join("\n"));
await build({
  configFile: path.join(root, "vite.config.ts"),
  root,
  publicDir: false,
  base: "./",
  define: {
    __PARSE_WORKER__: JSON.stringify(await worker.outputs[0].text()),
    "process.env.NODE_ENV": '"production"',
    "process.env.OPENUI_TELEMETRY_DISABLED": '"1"',
  },
  build: {
    outDir: out,
    emptyOutDir: true,
    minify: true,
    cssCodeSplit: false,
    rolldownOptions: {
      input: {
        panel: path.join(source, "panel.tsx"),
        host: path.join(source, "host.ts"),
      },
      output: {
        entryFileNames: "[name].js",
        chunkFileNames: "[name]-[hash].js",
        assetFileNames: "[name][extname]",
      },
    },
  },
});
const assets = await readdir(out);
if (!assets.includes("panel.js") || !assets.includes("host.js"))
  throw new Error("OpenUI bundle did not emit its panel and host scripts");
const stylesheet = assets.find((name) => name.endsWith(".css"));
if (!stylesheet) throw new Error("OpenUI bundle did not emit its stylesheet");
const csp =
  "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; worker-src blob:; img-src 'self' data:; connect-src 'none'; frame-src 'self'; base-uri 'none'; form-action 'none'";
const html = (title, body, entry) =>
  `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="${csp}"><title>${title}</title><link rel="icon" href="data:,"><link rel="stylesheet" href="${stylesheet}"></head><body>${body}<script type="module" src="${entry}.js"></script></body></html>`;
await writeFile(
  path.join(out, "panel.html"),
  html("RushDino OpenUI panel", '<div id="root"></div>', "panel"),
);
await writeFile(
  path.join(out, "index.html"),
  html(
    "RushDino OpenUI prototype",
    `<main class="host"><nav class="toolbar"><h1>Intelligent UI prototype</h1><div id="controls"></div><button id="remount">Remount</button><button id="theme">Toggle theme</button><button id="export">Export metrics</button></nav><div id="frames" class="frames"></div><footer><div id="status" role="status"></div><details><summary>Prototype state</summary><code id="state">{}</code></details><p>Trusted fixtures only · no model calls · no task mutations · reload clears local state</p></footer></main>`,
    "host",
  ),
);
await copyFile(
  path.join(root, "node_modules/@openuidev/react-lang/LICENSE"),
  path.join(out, "OPENUI-LICENSE.txt"),
);
const builtFiles = await Promise.all(
  assets
    .filter((name) => name.endsWith(".js") || name.endsWith(".css"))
    .map(async (name) => ({
      name,
      bytes: (await stat(path.join(out, name))).size,
    })),
);
await writeFile(
  path.join(out, "manifest.json"),
  JSON.stringify(
    {
      prototype: true,
      openui: "1.0.1",
      builtAt: new Date().toISOString(),
      files: builtFiles,
    },
    null,
    2,
  ),
);
console.log(`Shared OpenUI bundle: ${out}`);
// Ensure the manifest can be read before the native packager consumes it.
JSON.parse(await readFile(path.join(out, "manifest.json"), "utf8"));
