import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { request } from "@/lib/http";

type LimitsToday = {
  spentUsd: number;
  caps: { scope: string; capUsd: number | null }[];
};
export function SpendToday() {
  const query = useQuery({
    queryKey: ["limits", "today"],
    queryFn: ({ signal }) =>
      request<LimitsToday>("/api/limits/today", { signal }),
    refetchInterval: 30000,
    refetchIntervalInBackground: false,
  });
  const cap = query.data?.caps.find((item) => item.scope === "global")?.capUsd;
  if (query.isError)
    return (
      <Button
        variant="ghost"
        size="xs"
        className="chat-spend"
        onClick={() => void query.refetch()}
        title="Retry loading today's spending"
      >
        Spend unavailable
      </Button>
    );
  return (
    <span
      className="chat-spend"
      aria-label="Spend today"
      title={
        !query.data
          ? "Loading today’s spending…"
          : cap == null
            ? "Spend today · No daily cap · API-key calls only"
            : `Spend today · Daily cap $${cap.toFixed(2)} · API-key calls only`
      }
    >
      {query.data
        ? `$${query.data.spentUsd.toFixed(2)}${cap == null ? "" : ` / $${cap.toFixed(2)}`}`
        : "…"}
      <span>today</span>
    </span>
  );
}
