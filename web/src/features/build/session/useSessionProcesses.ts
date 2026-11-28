import { useQuery } from "@tanstack/react-query";
import { buildApi, buildKeys } from "../api";

/** How often the list is reread: often while the Processes tab is shown, slowly for its count. */
const LIST_REFRESH_MS = 2_000;
const COUNT_REFRESH_MS = 10_000;

/** The running processes of a session, for the Processes tab's count. */
export function useSessionProcesses(sessionId: string, live: boolean) {
  return useQuery({
    queryKey: buildKeys.processes(sessionId),
    queryFn: () => buildApi.listProcesses(sessionId),
    enabled: Boolean(sessionId),
    refetchInterval: live ? LIST_REFRESH_MS : COUNT_REFRESH_MS,
  });
}
