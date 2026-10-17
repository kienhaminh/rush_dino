import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { ScrollArea } from "@/components/ui/scroll-area";
import { QuietIcon } from "@/components/QuietIcon";
import { Empty, EmptyHeader, EmptyTitle } from "@/components/ui/empty";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import { PageHeading } from "../../components/PageHeading";
import { settingsApi, settingsKeys } from "./api";

const statusLabels = {
  connected: "Connected",
  signed_out: "Signed out",
  not_installed: "Not installed",
};
const agentIcons: Record<string, { src: string; neutral?: boolean }> = {
  "claude-code": { src: "/coding-agents/claudecode-color.svg" },
  codex: { src: "/coding-agents/codex-color.svg" },
  "gemini-cli": { src: "/coding-agents/geminicli-color.svg" },
  "cursor-agent": { src: "/coding-agents/cursor.svg", neutral: true },
  opencode: { src: "/coding-agents/opencode.svg", neutral: true },
  pi: { src: "/coding-agents/pi.svg", neutral: true },
};

export function CodingAgentsSettings() {
  const agents = useQuery({
    queryKey: settingsKeys.codingAgents,
    queryFn: ({ signal }) => settingsApi.codingAgents(signal),
    staleTime: 30_000,
    refetchOnWindowFocus: false,
    retry: false,
  });

  return (
    <ScrollArea
      className="settings-scroll min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Settings",
        className: "settings-page",
        role: "region",
        tabIndex: 0,
      }}
    >
      <div className="settings-column settings-coding-agents">
        <PageHeading
          title="Coding Agents"
          subtitle="Availability and sign-in status of supported coding agents."
        >
          <Button
            variant="ghost"
            size="sm"
            aria-label="Refresh coding agents"
            aria-busy={agents.isFetching}
            disabled={agents.isFetching}
            onClick={() => void agents.refetch()}
          >
            {agents.isFetching ? (
              <Spinner data-icon="inline-start" aria-hidden="true" />
            ) : (
              <QuietIcon name="refresh" data-icon="inline-start" />
            )}
            Refresh
          </Button>
        </PageHeading>
        <section
          className="settings-group"
          aria-label="Coding agent detection"
          aria-busy={agents.isFetching}
        >
          <AsyncContent
            pendingTitle="Detecting coding agents…"
            errorTitle="Could not detect coding agents"
            pending={agents.isPending}
            error={agents.data ? null : agents.error}
            retry={() => agents.refetch()}
          >
            {agents.data?.length ? (
              <>
                <ErrorNotice error={agents.error} />
                <div className="settings-list">
                  {agents.data.map((agent) => {
                    const icon = agentIcons[agent.id];
                    return (
                      <article
                        className="settings-row settings-coding-agent-row"
                        key={agent.id}
                        aria-label={agent.name}
                      >
                        {icon ? (
                          <img
                            className="settings-coding-agent-logo"
                            src={icon.src}
                            data-neutral={icon.neutral || undefined}
                            width={24}
                            height={24}
                            alt=""
                          />
                        ) : (
                          <QuietIcon name="term" size={24} />
                        )}
                        <div className="settings-row-content">
                          <h2 className="settings-row-name">{agent.name}</h2>
                          <div className="settings-coding-agent-meta">
                            <span
                              className="settings-connection"
                              data-state={agent.status}
                            >
                              {statusLabels[agent.status]}
                            </span>
                            {agent.version || agent.path ? (
                              <span className="settings-coding-agent-path">
                                {[agent.version, agent.path]
                                  .filter(Boolean)
                                  .join(" · ")}
                              </span>
                            ) : null}
                          </div>
                        </div>
                      </article>
                    );
                  })}
                </div>
                <p className="settings-footnote">
                  Sign-in status is detected locally; it does not verify a live
                  connection.
                </p>
              </>
            ) : (
              <Empty>
                <EmptyHeader>
                  <EmptyTitle>Coding agent detection unavailable.</EmptyTitle>
                </EmptyHeader>
              </Empty>
            )}
          </AsyncContent>
        </section>
      </div>
    </ScrollArea>
  );
}
