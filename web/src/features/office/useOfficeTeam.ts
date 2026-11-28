import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { agentKeys, agentsApi } from "@/features/agents/api";
import type { TeamMember } from "./PageProperties";

/** The team a page names (Owner, Reviewer, who wrote it): Main first, since the roster may not list it. */
export function useOfficeTeam() {
  const agentsQuery = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });
  return useMemo(() => {
    const agents = agentsQuery.data?.items ?? [];
    const mainName =
      agents.find((agent) => agent.id === "main")?.name || "Dino";
    const team: TeamMember[] = [
      { id: "main", name: mainName },
      ...agents
        .filter((agent) => agent.id !== "main")
        .map((agent) => ({ id: agent.id, name: agent.name })),
    ];
    const nameOf = (id: string) =>
      team.find((member) => member.id === id)?.name ?? id;
    return { team, mainName, nameOf };
  }, [agentsQuery.data]);
}
