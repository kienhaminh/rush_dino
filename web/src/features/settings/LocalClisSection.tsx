import { useQuery } from "@tanstack/react-query";
import { Terminal } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { ProviderLogo } from "@/components/ProviderLogo";
import { ErrorNotice } from "../../components/AsyncContent";
import { QuietIcon } from "../../components/QuietIcon";
import { settingsApi, settingsKeys } from "./api";

const CODING_CLI_META: Record<string, { label: string; logoKind: string }> = {
  codex: { label: "Codex", logoKind: "openai" },
  claude: { label: "Claude Code", logoKind: "anthropic" },
  agy: { label: "Antigravity", logoKind: "antigravity" },
  opencode: { label: "OpenCode", logoKind: "opencode" },
};

export function LocalClisSection() {
  const query = useQuery({
    queryKey: settingsKeys.capabilities,
    queryFn: ({ signal }) => settingsApi.capabilities(signal),
  });

  const clis = (query.data?.localClis ?? []).filter((cli) =>
    cli.capabilities.includes("coding"),
  );

  return (
    <section className="settings-group" aria-label="Coding Agent CLIs">
      <div className="settings-group-header">
        <h2 className="settings-group-title">Coding Agent CLIs</h2>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={query.isFetching}
          onClick={() => void query.refetch()}
        >
          <QuietIcon
            name="refresh"
            size={12}
            className={
              query.isFetching ? "motion-safe:animate-spin" : undefined
            }
          />
          {query.isFetching ? "Checking…" : "Check again"}
        </Button>
      </div>
      <Card variant="flush">
        <div className="settings-list">
          {query.isPending ? (
            <div className="settings-row">
              <p className="settings-row-description">
                Checking installed coding agent CLIs…
              </p>
            </div>
          ) : null}

          {query.error ? (
            <div className="settings-row">
              <ErrorNotice error={query.error} />
            </div>
          ) : null}

          {!query.isPending && !query.error && clis.length === 0 ? (
            <div className="settings-row">
              <p className="settings-row-description">
                No coding agent CLIs found.
              </p>
            </div>
          ) : null}

          {clis.map((cli) => {
            const meta = CODING_CLI_META[cli.id];
            return (
              <div className="settings-row" key={cli.id}>
                {meta ? (
                  <ProviderLogo kind={meta.logoKind} size={20} />
                ) : (
                  <Terminal className="size-5 shrink-0 text-icon" />
                )}
                <div className="settings-row-content">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <p className="settings-row-name">
                      {meta?.label ?? cli.binary}
                    </p>
                    <span className="font-mono text-xs text-muted-foreground">
                      {cli.binary}
                    </span>
                    {cli.capabilities.map((cap) => (
                      <Badge key={cap} variant="outline">
                        {cap}
                      </Badge>
                    ))}
                  </div>
                  {cli.available && cli.path ? (
                    <p className="settings-row-description font-mono">
                      {cli.path}
                    </p>
                  ) : (
                    <p className="settings-row-description">
                      Not installed on PATH — {cli.usageHint}
                    </p>
                  )}
                </div>
                <span
                  className="settings-connection"
                  data-state={cli.available ? "connected" : "missing"}
                >
                  {cli.available ? "Ready" : "Missing"}
                </span>
              </div>
            );
          })}
        </div>
      </Card>
    </section>
  );
}
