import { useQuery } from "@tanstack/react-query";
import { ErrorNotice } from "@/components/AsyncContent";
import { StatusDot, type StatusDotStatus } from "@/components/ui/status-dot";
import { request } from "@/lib/http";
import { SettingsGroup } from "../SettingsGroup";

type Connector = {
  name: string;
  status: { kind: "connecting" | "connected" | "error"; message?: string };
  tool_count: number;
};

const states: Record<
  Connector["status"]["kind"],
  { label: string; mark: StatusDotStatus }
> = {
  connecting: { label: "Connecting…", mark: "running" },
  connected: { label: "Connected", mark: "done" },
  error: { label: "Unavailable", mark: "failed" },
};

export function ConnectorsSection() {
  const connectors = useQuery({
    queryKey: ["mcp", "status"],
    queryFn: ({ signal }) =>
      request<Connector[]>("/api/mcp/status", { signal }),
    refetchInterval: 10000,
  });
  const items = connectors.data ?? [];

  return (
    <SettingsGroup title="Connectors">
      {connectors.error && (
        <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3">
          <ErrorNotice error={connectors.error} />
        </div>
      )}
      {!connectors.error && items.length === 0 && (
        <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3">
          <p className="mt-0.5 max-w-[470px] text-xs text-muted-foreground">
            {connectors.isPending
              ? "Loading connectors…"
              : "No MCP connectors configured."}
          </p>
        </div>
      )}
      {items.map(({ name, status, tool_count }) => (
        <div
          className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3"
          key={name}
        >
          <div className="min-w-0 flex-1">
            <p className="m-0 text-sm font-medium break-words">{name}</p>
            <p className="mt-0.5 max-w-[470px] text-xs text-muted-foreground">
              {tool_count} {tool_count === 1 ? "tool" : "tools"}
            </p>
          </div>
          <span
            className="flex items-center gap-2 text-sm text-muted-foreground"
            title={status.message}
          >
            <StatusDot status={states[status.kind].mark} />
            {states[status.kind].label}
          </span>
        </div>
      ))}
    </SettingsGroup>
  );
}
