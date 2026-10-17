import { fileURLToPath } from "node:url";
const root = fileURLToPath(new URL("../dist-openui/", import.meta.url));
const server = Bun.serve({
  hostname: "127.0.0.1",
  port: Number(process.env.OPENUI_PORT ?? 4174),
  async fetch(request) {
    const url = new URL(request.url);
    if (url.hostname !== "127.0.0.1")
      return new Response("Invalid host", { status: 403 });
    const name = url.pathname === "/" ? "index.html" : url.pathname.slice(1);
    if (!/^[a-zA-Z0-9.-]+$/.test(name))
      return new Response("Not found", { status: 404 });
    const file = Bun.file(root + name);
    if (!(await file.exists()))
      return new Response("Not found", { status: 404 });
    return new Response(file, {
      headers: {
        "Access-Control-Allow-Origin": "*",
        "Cache-Control": "no-store",
      },
    });
  },
});
console.log(`OpenUI prototype: ${server.url}`);
