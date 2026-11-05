import type { CSSProperties, ReactNode, RefObject } from "react";
import { AlertCircleIcon } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";

/** Places a panel in the reply's flow with no chrome; only notices are visible. */
export function PanelShell({
  sectionRef,
  status,
  notice,
  announce,
  style,
  children,
}: {
  sectionRef?: RefObject<HTMLElement | null>;
  status: string;
  notice?: string;
  announce: boolean;
  style?: CSSProperties;
  children: ReactNode;
}) {
  return (
    <section
      ref={sectionRef}
      className="mt-3 flex min-w-0 flex-col"
      style={style}
      aria-label="Interactive panel"
    >
      {children}
      <p
        className={notice ? "mt-2 text-xs text-muted-foreground" : "sr-only"}
        aria-live={announce ? "polite" : "off"}
      >
        {notice || status}
      </p>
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
    <div className="flex min-w-0 flex-col items-start gap-3 [overflow-wrap:anywhere]">
      <Alert appearance="inline" variant="destructive">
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
