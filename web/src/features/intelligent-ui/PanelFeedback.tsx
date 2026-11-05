import { AlertCircleIcon } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Skeleton } from "@/components/ui/skeleton";

export function PanelLoading({
  label = "Loading saved panel state…",
}: {
  label?: string;
}) {
  return (
    <div className="flex flex-col gap-6 p-6" role="status" aria-busy="true">
      <p className="sr-only">{label}</p>
      <div className="flex flex-col gap-3" aria-hidden="true">
        <Skeleton className="h-5 w-1/2" />
        <Skeleton className="h-4 w-3/4" />
      </div>
      <div className="grid grid-cols-2 gap-4" aria-hidden="true">
        <Skeleton className="h-16" />
        <Skeleton className="h-16" />
      </div>
      <div className="flex flex-col gap-3" aria-hidden="true">
        {[0, 1, 2, 3].map((row) => (
          <Skeleton key={row} className="h-10 w-full" />
        ))}
      </div>
    </div>
  );
}

export function PanelFallback({
  reason,
  summary,
}: {
  reason: string;
  summary?: string;
}) {
  return (
    <div className="panel-fallback">
      <ScrollArea className="h-full" viewportProps={{ tabIndex: 0 }}>
        <div className="panel-fallback-content">
          <Alert appearance="inline" variant="destructive">
            <AlertCircleIcon />
            <AlertTitle>Interactive view unavailable</AlertTitle>
            <AlertDescription>{reason}</AlertDescription>
          </Alert>
          {summary && <p>{summary}</p>}
        </div>
      </ScrollArea>
    </div>
  );
}
