import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Square } from "lucide-react";
import { cn } from "cn";
import { Button } from "@/components/ui/button";
import { StatusDot } from "@/components/ui/status-dot";
import { parseAnsiLines, type AnsiSegment, type AnsiStyle } from "./session/ansi";
import {
  buildApi,
  buildKeys,
  type BackgroundProcess,
  type BackgroundProcessLine,
} from "./api";
import { Note } from "./files/BuildFileViews";
import { errorText } from "./files/buildFiles";
import { useSessionProcesses } from "./session/useSessionProcesses";

/** How often a running process's output is reread while the tab is shown. */
const OUTPUT_REFRESH_MS = 1_000;
/** The output the tab keeps, as the server does. */
const MAX_LINES = 20_000;

function clock(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime())
    ? ""
    : date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function processMeta(process: BackgroundProcess): string {
  const who = process.owner?.actor;
  const since = clock(process.startedAt);
  if (process.state === "running")
    return [who, `since ${since}`, "running"].filter(Boolean).join(" · ");
  const ended = process.endedAt ? `–${clock(process.endedAt)}` : "";
  const result =
    process.exitCode !== null && process.exitCode !== undefined
      ? `exit ${process.exitCode}`
      : process.stopReason
        ? process.stopReason.replace(/_/g, " ")
        : "stopped";
  return [who, `${since}${ended}`, result].filter(Boolean).join(" · ");
}

/** The Processes tab: the session's background processes and the opened one's output. */
export function ProcessesTab({
  sessionId,
  processId,
  onOpen,
}: {
  sessionId: string;
  processId?: string;
  onOpen: (processId: string) => void;
}) {
  const query = useSessionProcesses(sessionId, true);
  if (query.isPending) return <Note>Reading the processes…</Note>;
  if (query.isError) return <Note>{errorText(query.error)}</Note>;
  const items = query.data.items;
  const opened = items.find((item) => item.id === processId) ?? items[0];
  if (!opened)
    return (
      <Note>
        No background processes. A bot that starts a dev server or a watcher for
        this session shows it here.
      </Note>
    );
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <ul
        aria-label="Session processes"
        className="flex max-h-48 shrink-0 flex-col overflow-y-auto border-b border-hair px-2 py-1.5"
      >
        {items.map((item) => (
          <li key={item.id}>
            <button
              type="button"
              aria-current={item.id === opened.id ? "true" : undefined}
              onClick={() => onOpen(item.id)}
              className={cn(
                "flex w-full flex-col gap-0.5 rounded-md px-2 py-1.5 text-left hover:bg-item",
                item.id === opened.id && "bg-sidebar-accent",
              )}
            >
              <span className="flex min-w-0 items-center gap-2">
                <StatusDot
                  status={
                    item.state === "running"
                      ? "running"
                      : item.exitCode === 0
                        ? "done"
                        : item.state === "exited"
                          ? "failed"
                          : "idle"
                  }
                />
                <span className="min-w-0 truncate font-mono text-xs text-foreground">
                  {item.name ? `${item.name} · ${item.command}` : item.command}
                </span>
              </span>
              <span className="pl-4 text-xs text-subtle-foreground">
                {processMeta(item)}
              </span>
            </button>
          </li>
        ))}
      </ul>
      <ProcessOutput key={opened.id} sessionId={sessionId} process={opened} />
    </div>
  );
}

/** One process's output as a read-only terminal, following new lines while scrolled to the end. */
function ProcessOutput({
  sessionId,
  process,
}: {
  sessionId: string;
  process: BackgroundProcess;
}) {
  const client = useQueryClient();
  const [lines, setLines] = useState<BackgroundProcessLine[]>([]);
  const [error, setError] = useState<unknown>(null);
  const cursor = useRef<number | undefined>(undefined);
  const running = process.state === "running";

  useEffect(() => {
    let live = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const read = async () => {
      try {
        // Read until caught up: one page holds at most 500 lines.
        for (;;) {
          const page = await buildApi.getProcessLogs(
            process.id,
            cursor.current,
          );
          if (!live) return;
          cursor.current = page.next;
          if (page.lines.length > 0)
            setLines((prev) => {
              const next = prev.concat(page.lines);
              return next.length > MAX_LINES
                ? next.slice(next.length - MAX_LINES)
                : next;
            });
          if (!page.truncated) break;
        }
        setError(null);
      } catch (err) {
        if (live) setError(err);
      }
      if (live && running) timer = setTimeout(read, OUTPUT_REFRESH_MS);
    };
    void read();
    return () => {
      live = false;
      if (timer) clearTimeout(timer);
    };
  }, [process.id, running]);

  const stop = useMutation({
    mutationFn: () => buildApi.stopProcess(process.id),
    onSettled: () =>
      client.invalidateQueries({ queryKey: buildKeys.processes(sessionId) }),
  });

  const segments = useMemo(() => {
    const state: AnsiStyle = {};
    return parseAnsiLines(
      lines.map((line) => line.text),
      state,
    );
  }, [lines]);

  // Follow the end only while the operator is already there.
  const scroller = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && atEnd.current) el.scrollTop = el.scrollHeight;
  }, [segments]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-10 shrink-0 items-center gap-2 border-b border-hair px-3 text-xs text-subtle-foreground">
        <span className="min-w-0 flex-1 truncate font-mono text-foreground">
          {process.name ?? process.command}
        </span>
        <span className="tabular-nums">
          {lines.length.toLocaleString()}{" "}
          {lines.length === 1 ? "line" : "lines"}
        </span>
        {running ? (
          <Button
            type="button"
            size="xs"
            variant="secondary"
            onClick={() => stop.mutate()}
            disabled={stop.isPending}
          >
            <Square />
            Stop
          </Button>
        ) : null}
      </div>
      {error || stop.error ? (
        <Note>{errorText(error ?? stop.error)}</Note>
      ) : null}
      <div
        ref={scroller}
        role="log"
        aria-label={`Output of ${process.name ?? process.command}`}
        onScroll={(event) => {
          const el = event.currentTarget;
          atEnd.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
        }}
        className="min-h-0 flex-1 overflow-auto bg-surface-sunken py-2 font-mono text-xs leading-5"
      >
        {lines.length === 0 ? (
          <p className="px-3 text-subtle-foreground">No output yet.</p>
        ) : (
          <table className="w-max min-w-full border-collapse">
            <tbody>
              {lines.map((entry, index) => {
                const line = segments[index] ?? [];
                return (
                  <tr key={entry.seq}>
                    <td className="px-2 text-right align-top text-subtle-foreground select-none tabular-nums">
                      {entry.seq + 1}
                    </td>
                    <td className="pr-3 pl-2 whitespace-pre text-foreground">
                      {line.length === 0
                        ? " "
                        : line.map((segment, at) => (
                            <AnsiText key={at} segment={segment} />
                          ))}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}

function AnsiText({ segment }: { segment: AnsiSegment }) {
  const { text, fg, bg, bold, dim, italic, underline, inverse } = segment;
  const color = inverse ? (bg ?? "var(--surface-sunken)") : fg;
  const background = inverse ? (fg ?? "var(--foreground)") : bg;
  if (!color && !background && !bold && !dim && !italic && !underline)
    return <>{text}</>;
  return (
    <span
      className={cn(
        "ansi-run",
        bold && "font-semibold",
        dim && "opacity-70",
        italic && "italic",
        underline && "underline",
      )}
      style={{ "--ansi-fg": color, "--ansi-bg": background } as CSSProperties}
    >
      {text}
    </span>
  );
}
