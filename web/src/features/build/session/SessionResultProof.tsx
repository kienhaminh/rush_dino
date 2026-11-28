import { useQuery } from "@tanstack/react-query";
import { StatusDot } from "@/components/ui/status-dot";
import { buildApi, buildKeys } from "../api";
import { pullRequestFacts } from "../buildMeta";

/** Pull request checks and review status shown inside a finished Build Result card. */
export function SessionResultProof({ sessionId }: { sessionId: string }) {
  const gitQuery = useQuery({
    queryKey: buildKeys.sessionGit(sessionId),
    queryFn: () => buildApi.getSessionGit(sessionId),
    enabled: Boolean(sessionId),
  });
  const pullRequest = gitQuery.data?.pullRequest;
  const facts =
    pullRequest?.state === "found" ? pullRequestFacts(pullRequest.pr) : [];
  if (facts.length === 0) return null;
  return (
    <ul aria-label="Proof" className="flex flex-wrap gap-1.5">
      {facts.map((fact) => (
        <li
          key={fact.label}
          className="flex h-6 items-center gap-1.5 rounded-full bg-item px-2.5 text-xs text-muted-foreground"
        >
          <StatusDot status={fact.tone} size="sm" />
          {fact.label}
        </li>
      ))}
    </ul>
  );
}
