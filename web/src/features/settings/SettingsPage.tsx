import { useState } from "react";
import type { ReactNode } from "react";
import { useSearchParams } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { AsyncContent } from "../../components/AsyncContent";
import { PageHeading } from "../../components/PageHeading";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";
import { ProviderEditor } from "./ProviderEditor";
import { ProviderRow } from "./ProviderRow";
import { SettingsForm } from "./SettingsForm";
import { ModelSelectionControl } from "./ModelSelectionControl";
import { AppearanceControl } from "./AppearanceControl";
import { IdentitySettings } from "./IdentitySettings";
import { OpenRouterSection } from "./OpenRouterSection";
import "./settings.css";
import { MetricsPage } from "../metrics/MetricsPage";
import { CodingAgentsSettings } from "./CodingAgentsSettings";

function SettingsGroup({
  title,
  label,
  children,
}: {
  title?: string;
  label?: string;
  children: ReactNode;
}) {
  return (
    <section className="settings-group" aria-label={title || label}>
      {title ? <h2 className="settings-group-title">{title}</h2> : null}
      <div className="settings-list">{children}</div>
    </section>
  );
}

export function SettingsPage() {
  const [params] = useSearchParams();
  const providersView = params.get("section") === "providers";
  const metricsView = params.get("section") === "metrics";
  const codingAgentsView = params.get("section") === "agents";
  const config = useQuery({
    queryKey: settingsKeys.config,
    queryFn: ({ signal }) => settingsApi.config(signal),
    enabled: !providersView && !metricsView && !codingAgentsView,
  });
  const profiles = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
    enabled: providersView,
  });
  // The workspace owns health polling; observe its shared result here.
  const health = useQuery({ queryKey: ["health"], enabled: false });
  const [editing, setEditing] = useState<ProviderProfile | "new" | null>(null);
  const [addingKind, setAddingKind] = useState("ollama");
  const connection = health.isSuccess
    ? "Connected"
    : health.isPending
      ? "Connecting"
      : "Disconnected";
  const providerGroups = [
    {
      label: "Subscriptions",
      items:
        profiles.data?.filter(
          (profile) =>
            profile.auth_method === "oauth" &&
            profile.provider_kind !== "openrouter",
        ) ?? [],
    },
    {
      label: "API keys and local models",
      items:
        profiles.data?.filter(
          (profile) =>
            profile.auth_method !== "oauth" &&
            profile.provider_kind !== "openrouter",
        ) ?? [],
    },
  ];

  if (metricsView) return <MetricsPage />;
  if (codingAgentsView) return <CodingAgentsSettings />;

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
      <div className="settings-column">
        <PageHeading
          title={providersView ? "Providers" : "General"}
          subtitle={
            providersView
              ? "Manage the AI providers available to your workspace."
              : "Appearance, behavior and your local server connection."
          }
        >
          {providersView ? (
            <Button
              size="sm"
              type="button"
              onClick={() => {
                setAddingKind("ollama");
                setEditing("new");
              }}
            >
              <Plus data-icon="inline-start" />
              Add provider
            </Button>
          ) : null}
        </PageHeading>
        <AsyncContent
          pending={providersView ? profiles.isPending : config.isPending}
          error={providersView ? profiles.error : config.error}
          retry={() => (providersView ? profiles.refetch() : config.refetch())}
        >
          {providersView ? (
            <div role="region" aria-label="Provider settings">
              {providerGroups
                .filter((group) => group.items.length)
                .map((group) => (
                  <SettingsGroup title={group.label} key={group.label}>
                    {group.items.map((profile) => (
                      <ProviderRow
                        key={profile.id}
                        profile={profile}
                        onEdit={() => setEditing(profile)}
                      />
                    ))}
                  </SettingsGroup>
                ))}
              <OpenRouterSection
                profiles={
                  profiles.data?.filter(
                    (profile) => profile.provider_kind === "openrouter",
                  ) ?? []
                }
                onAdd={() => {
                  setAddingKind("openrouter");
                  setEditing("new");
                }}
                onEdit={setEditing}
              />
              {profiles.data?.length ? (
                <p className="settings-footnote">
                  Choose a provider and model in the chat composer for each
                  turn. Connection tests send a short request with the default
                  model and may use tokens.
                </p>
              ) : null}
            </div>
          ) : config.data ? (
            <div role="region" aria-label="General settings">
              <SettingsGroup label="Local server">
                <div className="settings-row">
                  <div className="settings-row-content">
                    <h2 className="settings-row-name">Server</h2>
                    <div className="settings-server-meta">
                      <span
                        className="settings-connection"
                        data-state={connection.toLowerCase()}
                        role="status"
                      >
                        {connection}
                      </span>
                      <span className="settings-server-address">
                        {config.data.host}:{config.data.port}
                      </span>
                    </div>
                  </div>
                  {health.isError ? (
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={() => void health.refetch()}
                    >
                      Retry connection
                    </Button>
                  ) : null}
                </div>
                <div className="settings-row">
                  <span className="settings-row-name">Runtime home</span>
                  <span className="settings-path" title={config.data.data_dir}>
                    {config.data.data_dir}
                  </span>
                </div>
              </SettingsGroup>
              <SettingsGroup title="Identity">
                <IdentitySettings />
              </SettingsGroup>
              <SettingsGroup label="Appearance">
                <div className="settings-row settings-appearance-row">
                  <div className="settings-row-content">
                    <h2 className="settings-row-name">Appearance</h2>
                    <p className="settings-row-description">
                      Follow your device, or always use the light or dark
                      appearance.
                    </p>
                  </div>
                  <AppearanceControl />
                </div>
              </SettingsGroup>
              <SettingsGroup title="Models">
                <ModelSelectionControl config={config.data} />
              </SettingsGroup>
              <SettingsGroup title="Runtime">
                <SettingsForm config={config.data} />
              </SettingsGroup>
            </div>
          ) : null}
        </AsyncContent>
        {editing ? (
          <ProviderEditor
            profile={editing === "new" ? undefined : editing}
            initialKind={addingKind}
            onClose={() => setEditing(null)}
          />
        ) : null}
      </div>
    </ScrollArea>
  );
}
