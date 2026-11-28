import { Skeleton } from "@/components/ui/skeleton";

function ChartPlaceholder() {
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <Skeleton className="h-4 w-36" />
      <Skeleton className="h-3 w-48 max-w-full" />
      <Skeleton className="mt-3 h-56 w-full" />
    </div>
  );
}

function RowsPlaceholder() {
  return (
    <div className="flex flex-col gap-6">
      {Array.from({ length: 5 }, (_, i) => (
        <div key={i} className="flex items-center justify-between gap-4">
          <Skeleton className="h-4 w-2/5" />
          <Skeleton className="h-4 w-1/5" />
        </div>
      ))}
    </div>
  );
}

export function MetricsSkeleton({
  view = "overview",
  label = "Loading metrics…",
}: {
  view?: string;
  label?: string;
}) {
  const rows = ["compare", "bottlenecks"].includes(view);
  return (
    <div
      className="min-w-0"
      role="status"
      aria-label={label}
      aria-busy="true"
    >
      <span className="sr-only">{label}</span>
      <div aria-hidden="true">
        {rows ? (
          <div className="grid grid-cols-2 gap-6 max-sm:grid-cols-1">
            {Array.from({ length: 2 }, (_, i) => (
              <div className="space-y-5" key={i}>
                <Skeleton className="h-5 w-32" />
                <RowsPlaceholder />
              </div>
            ))}
          </div>
        ) : (
          <div className="space-y-7">
            {["overview", "tools"].includes(view) && (
              <div className="grid grid-cols-4 gap-6 max-sm:grid-cols-2 max-sm:gap-5">
                {[0, 1, 2, 3].map((i) => (
                  <div className="space-y-3" key={i}>
                    <Skeleton className="h-3 w-20 max-w-full" />
                    <Skeleton className="h-8 w-24 max-w-full" />
                    <Skeleton className="h-3 w-28 max-w-full" />
                  </div>
                ))}
              </div>
            )}
            <div
              className={
                view === "overview"
                  ? "grid grid-cols-2 gap-6 max-sm:grid-cols-1"
                  : undefined
              }
            >
              <ChartPlaceholder />
              {view === "overview" && <ChartPlaceholder />}
            </div>
            {view === "tools" ? (
              <div className="space-y-4">
                <Skeleton className="h-4 w-40" />
                <Skeleton className="h-40 w-full" />
              </div>
            ) : (
              view !== "cache" && <RowsPlaceholder />
            )}
          </div>
        )}
      </div>
    </div>
  );
}
