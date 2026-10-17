import { mkdir, readFile, writeFile, copyFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";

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
const built = await Bun.build({
  entrypoints: [path.join(source, "panel.tsx"), path.join(source, "host.ts")],
  outdir: out,
  target: "browser",
  format: "iife",
  minify: true,
  define: {
    __PARSE_WORKER__: JSON.stringify(await worker.outputs[0].text()),
    "process.env.NODE_ENV": '"production"',
    "process.env.OPENUI_TELEMETRY_DISABLED": '"1"',
  },
});
if (!built.success) throw new Error(built.logs.join("\n"));
const csp =
  "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; worker-src blob:; img-src 'self' data:; connect-src 'none'; frame-src 'self'; base-uri 'none'; form-action 'none'";
await copyFile(
  path.join(source, "prototype.css"),
  path.join(out, "prototype.css"),
);
const html = (title, body, entry) =>
  `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="${csp}"><title>${title}</title><link rel="icon" href="data:,"><link rel="stylesheet" href="prototype.css"></head><body>${body}<script src="${entry}.js"></script></body></html>`;
await writeFile(
  path.join(out, "panel.html"),
  html("RushDino OpenUI panel", '<div id="root"></div>', "panel"),
);
await writeFile(
  path.join(out, "index.html"),
  html(
    "RushDino OpenUI prototype",
    `<main class="host"><nav class="toolbar"><h1>Intelligent UI prototype</h1><label>Panels <select id="count"><option>0</option><option selected>1</option><option>2</option></select></label><label>Fixture <select id="fixture"><option value="dashboard">Dashboard</option><option value="long">200 rows</option><option value="invalid">Invalid source</option><option value="oversized">Oversized source</option></select></label><button id="remount">Remount</button><button id="theme">Toggle theme</button><button id="export">Export metrics</button></nav><div id="frames" class="frames"></div><footer><div id="status" role="status"></div><details><summary>Prototype state</summary><code id="state">{}</code></details><p>Trusted fixtures only · no model calls · no task mutations · reload clears local state</p></footer></main>`,
    "host",
  ),
);
await copyFile(
  path.join(root, "node_modules/@openuidev/react-lang/LICENSE"),
  path.join(out, "OPENUI-LICENSE.txt"),
);
await writeFile(
  path.join(out, "manifest.json"),
  JSON.stringify(
    {
      prototype: true,
      openui: "1.0.1",
      builtAt: new Date().toISOString(),
      files: built.outputs.map((o) => ({
        name: path.basename(o.path),
        bytes: o.size,
      })),
    },
    null,
    2,
  ),
);
console.log(`Shared OpenUI bundle: ${out}`);
// Ensure the manifest can be read before the native packager consumes it.
JSON.parse(await readFile(path.join(out, "manifest.json"), "utf8"));
