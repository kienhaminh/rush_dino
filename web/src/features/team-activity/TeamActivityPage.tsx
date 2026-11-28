import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useSearchParams } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { agentsApi, agentKeys } from "../agents/api";
import { ActivityFeed } from "./ActivityFeed";
import { ActivityFilters } from "./ActivityFilters";

export function TeamActivityPage() {
  const [searchParams, setSearchParams] = useSearchParams();
  const [agent, setAgent] = useState(() => searchParams.get("agent") ?? "");
  const [state, setState] = useState("");
  const [range, setRange] = useState("");
  const [date, setDate] = useState("");
  const [kind, setKind] = useState("");
  const updateAgent = (next: string) => {
    setAgent(next);
    const params = new URLSearchParams(searchParams);
    if (next) params.set("agent", next);
    else params.delete("agent");
    setSearchParams(params, { replace: true });
  };
  const agents = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });
  const agentOptions = [
    { value: "", label: "All agents" },
    ...(agent &&
    agent !== "main" &&
    !agents.data?.items.some((a) => a.id === agent)
      ? [{ value: agent, label: agent }]
      : []),
    ...(!agents.data?.items.some((a) => a.id === "main")
      ? [{ value: "main", label: "Dino" }]
      : []),
    ...(agents.data?.items.map((a) => ({ value: a.id, label: a.name })) ?? []),
  ];
  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        className: "page",
        "aria-label": "Team Activity",
        role: "region",
      }}
    >
      {agents.isError && (
        <p role="alert" className="mb-3 text-xs text-muted-foreground">
          Agent names unavailable; saved agent IDs are shown.{" "}
          <Button
            variant="ghost"
            size="xs"
            onClick={() => void agents.refetch()}
          >
            Retry names
          </Button>
        </p>
      )}
      <ActivityFeed
        key={`${agent}:${state}:${range}:${date}:${kind}`}
        agent={agent}
        state={state}
        range={range}
        date={date}
        kind={kind}
        agents={agents.data?.items ?? []}
        setAgent={updateAgent}
        filters={
          <ActivityFilters
            agent={agent}
            kind={kind}
            date={date}
            range={range}
            state={state}
            agentOptions={agentOptions}
            onAgentChange={updateAgent}
            onKindChange={setKind}
            onDateChange={setDate}
            onRangeChange={setRange}
            onStateChange={setState}
          />
        }
      />
    </ScrollArea>
  );
}
