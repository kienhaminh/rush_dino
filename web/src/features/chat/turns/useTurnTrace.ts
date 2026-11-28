import { useQuery } from "@tanstack/react-query";
import { request, segment } from "@/lib/http";
import type { Trace } from "@/components/conversation/MessageTrace";

/**
 * A turn's trace. `live` polls every second, through the 404 the server
 * returns until the run's root span is written; a finished turn loads once.
 */
export function useTurnTrace(
  traceId: string | null | undefined,
  { live = false, enabled = true }: { live?: boolean; enabled?: boolean } = {},
): Trace | undefined {
  return useQuery({
    queryKey: ["turn-trace", traceId],
    queryFn: ({ signal }) =>
      request<Trace>(`/api/traces/${segment(traceId!)}`, { signal }),
    enabled: !!traceId && enabled,
    retry: live,
    refetchInterval: (query) => {
      const root = query.state.data?.root?.span;
      return live || root?.status === "running" ? 1000 : false;
    },
  }).data;
}
