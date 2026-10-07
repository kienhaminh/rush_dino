import { useQuery } from "@tanstack/react-query";
import { agentsApi } from "./api";

export function useWorkingAgents() {
  const activity = useQuery({
    queryKey: ["agents", "activity"],
    queryFn: ({ signal }) => agentsApi.activity(signal),
    refetchInterval: 5000,
    refetchIntervalInBackground: false,
    retry: 1,
  });
  return new Set(
    activity.isError
      ? []
      : activity.data?.lanes
          .filter((lane) => lane.summary.nowCount > 0)
          .map((lane) => lane.agentId),
  );
}
