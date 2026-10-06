import { spawn } from "node:child_process";
import { createServer } from "vite";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
if (!process.env.RUSHDINO_HOME && !process.env.RUSHDINO_API_SECRET) {
  throw new Error(
    "Set RUSHDINO_HOME to the runtime directory, or RUSHDINO_API_SECRET for an explicitly selected server.",
  );
}
const port = Number(process.env.RUSHDINO_WEB_VITE_PORT ?? 5173);
if (!Number.isInteger(port) || port < 1 || port > 65535)
  throw new Error("Invalid RUSHDINO_WEB_VITE_PORT");
const gateway = spawn(process.execPath, ["server.mjs"], {
  cwd: root,
  stdio: "inherit",
  env: { ...process.env, RUSHDINO_WEB_DEV_ORIGIN: `http://127.0.0.1:${port}` },
});
let vite;
let stopping = false;
async function shutdown(code) {
  if (stopping) return;
  stopping = true;
  await vite?.close();
  if (gateway.exitCode === null) gateway.kill("SIGTERM");
  process.exitCode = code;
}
process.once("SIGINT", () => void shutdown(0));
process.once("SIGTERM", () => void shutdown(0));
gateway.once("error", (error) => {
  console.error(error.message);
  void shutdown(1);
});
gateway.once("exit", (code) => {
  if (!stopping) void shutdown(code ?? 1);
});
try {
  vite = await createServer({ root });
  if (stopping) await vite.close();
  else {
    await vite.listen();
    vite.printUrls();
  }
} catch (error) {
  console.error(
    error instanceof Error
      ? error.message
      : "Failed to start development server",
  );
  await shutdown(1);
}
