import { useQuery } from "@tanstack/react-query";
import { Terminal } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ProviderLogo } from "@/components/ProviderLogo";
import { ErrorNotice } from "@/components/AsyncContent";
import { QuietIcon } from "@/components/QuietIcon";
import { settingsApi, settingsKeys } from "../api";
import { SettingsGroup } from "../SettingsGroup";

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
    <SettingsGroup
      title="Coding Agent CLIs"
      action={
        <Button
          type="button"
          variant="ghost"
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
      }
    >
      {query.isPending ? (
        <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3">
          <p className="mt-0.5 max-w-[470px] text-xs text-muted-foreground">
            Checking installed coding agent CLIs…
          </p>
        </div>
      ) : null}

      {query.error ? (
        <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3">
          <ErrorNotice error={query.error} />
        </div>
      ) : null}

      {!query.isPending && !query.error && clis.length === 0 ? (
        <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3">
          <p className="mt-0.5 max-w-[470px] text-xs text-muted-foreground">
            No coding agent CLIs found.
          </p>
        </div>
      ) : null}

      {clis.map((cli) => {
        const meta = CODING_CLI_META[cli.id];
        return (
          <div
            className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3"
            key={cli.id}
          >
            {meta ? (
              <ProviderLogo kind={meta.logoKind} size={20} />
            ) : (
              <Terminal className="size-5 shrink-0 text-icon" />
            )}
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-1.5">
                <p className="m-0 text-sm font-medium break-words">
                  {meta?.label ?? cli.binary}
                </p>
                <span className="font-mono text-xs text-subtle-foreground">
                  {cli.binary}
                </span>
                {cli.capabilities.map((cap) => (
                  <Badge key={cap} variant="secondary">
                    {cap}
                  </Badge>
                ))}
              </div>
              {cli.available && cli.path ? (
                <p className="mt-0.5 max-w-[470px] font-mono text-xs break-words text-muted-foreground">
                  {cli.path}
                </p>
              ) : (
                <p className="mt-0.5 max-w-[470px] text-xs text-muted-foreground">
                  Not installed on PATH — {cli.usageHint}
                </p>
              )}
            </div>
            <span
              className="inline-flex flex-none items-center gap-2 text-sm text-muted-foreground"
              data-state={cli.available ? "connected" : "missing"}
            >
              <i
                className={
                  cli.available
                    ? "size-1.5 flex-none rounded-full bg-success-fill"
                    : "size-1.5 flex-none rounded-full bg-icon"
                }
                aria-hidden="true"
              />
              {cli.available ? "Ready" : "Missing"}
            </span>
          </div>
        );
      })}
    </SettingsGroup>
  );
}
