const ENTRY = /<script\b[^>]*\btype="module"[^>]*\bsrc="([^"]+)"/;

/** The module entry script `html` loads, or null when it names none. */
export function entryScript(html: string): string | null {
  return ENTRY.exec(html)?.[1] ?? null;
}

/** Reloads when the served app entry differs from `running`; returns whether it did. */
export async function reloadIfRebuilt(
  running: string | null,
  load = () => fetch("/", { cache: "no-store" }).then((r) => r.text()),
  reload = () => window.location.reload(),
): Promise<boolean> {
  if (!running) return false;
  const served = entryScript(await load().catch(() => ""));
  if (!served || served === running) return false;
  reload();
  return true;
}
