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
        <div className="settings-row">
          <ErrorNotice error={connectors.error} />
        </div>
      )}
      {!connectors.error && items.length === 0 && (
        <div className="settings-row">
          <p className="settings-row-description">
            {connectors.isPending
              ? "Loading connectors…"
              : "No MCP connectors configured."}
          </p>
        </div>
      )}
      {items.map(({ name, status, tool_count }) => (
        <div className="settings-row" key={name}>
          <div className="settings-row-content">
            <p className="settings-row-name">{name}</p>
            <p className="settings-row-description">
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
