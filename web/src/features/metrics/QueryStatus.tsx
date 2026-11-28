import { Button } from "@/components/ui/button";
import { messageOf } from "@/lib/http";
import { MetricsSkeleton } from "./MetricsSkeleton";

export function QueryStatus({
  pending,
  error,
  retry,
  view,
}: {
  view: string;
  pending: boolean;
  error: unknown;
  retry: () => unknown;
}) {
  if (pending) return <MetricsSkeleton view={view} />;
  if (error)
    return (
      <div
        className="flex flex-wrap items-center justify-between gap-3 text-sm text-destructive"
        role="alert"
      >
        <span>{messageOf(error)}</span>
        <Button size="sm" variant="outline" onClick={() => void retry()}>
          Retry
        </Button>
      </div>
    );
  return null;
}
