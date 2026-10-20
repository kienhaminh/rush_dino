import type { CSSProperties, ReactNode, RefObject } from "react";
import { AlertCircleIcon, CheckIcon, LayoutDashboardIcon } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";

/** The host chrome around an interactive panel: title, snapshot time and status. */
export function PanelShell({
  sectionRef,
  snapshotAt,
  status,
  done,
  announce,
  style,
  children,
}: {
  sectionRef?: RefObject<HTMLElement | null>;
  snapshotAt?: string;
  status: string;
  done: boolean;
  announce: boolean;
  style?: CSSProperties;
  children: ReactNode;
}) {
  const snapshotLabel = Number.isFinite(Date.parse(snapshotAt ?? ""))
    ? `Snapshot ${new Date(snapshotAt!).toLocaleString()}`
    : "Saved snapshot";
  return (
    <section
      ref={sectionRef}
      className="mt-3 flex min-w-0 flex-col overflow-hidden rounded-lg border bg-card"
      style={style}
      aria-label="Interactive panel"
    >
      <header className="flex min-h-9 min-w-0 items-center gap-2 border-b px-3 py-1.5">
        <LayoutDashboardIcon
          className="size-3.5 shrink-0 text-primary"
          aria-hidden="true"
        />
        <span className="text-sm font-medium">Interactive view</span>
        <Badge variant="secondary">Read-only</Badge>
        <span className="ml-auto truncate text-xs text-muted-foreground tabular-nums">
          {snapshotLabel}
        </span>
      </header>
      {children}
      <footer
        className="flex min-h-8 min-w-0 items-center gap-2 border-t px-3 py-1.5 text-xs text-muted-foreground"
        aria-live={announce ? "polite" : "off"}
      >
        {done && <CheckIcon className="size-3.5 shrink-0" aria-hidden="true" />}
        <span className="min-w-0">{status}</span>
      </footer>
    </section>
  );
}

/** Shown in place of the panel when it cannot render; the text summary stays. */
export function PanelUnavailable({
  reason,
  summary,
  onRetry,
}: {
  reason: string;
  summary: string;
  onRetry?: () => void;
}) {
  return (
    <div className="flex min-w-0 flex-col items-start gap-3 p-3 [overflow-wrap:anywhere]">
      <Alert variant="destructive">
        <AlertCircleIcon />
        <AlertTitle>Interactive view unavailable</AlertTitle>
        <AlertDescription>{reason}</AlertDescription>
      </Alert>
      <p
        className="whitespace-pre-wrap text-sm leading-relaxed text-muted-foreground"
        aria-label="Interactive panel summary"
      >
        {summary}
      </p>
      {onRetry && (
        <Button type="button" variant="outline" size="sm" onClick={onRetry}>
          Try again
        </Button>
      )}
    </div>
  );
}
