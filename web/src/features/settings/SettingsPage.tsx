import { AutoCompactionSettings } from "./AutoCompactionSettings";
import { TypeSafeCredential } from "./TypeSafeCredential";
import { useState } from "react";
import type { ReactNode } from "react";
import { Navigate, useSearchParams } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { Card } from "@/components/ui/card";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { AsyncContent } from "../../components/AsyncContent";
import { PageHeading } from "../../components/PageHeading";
import { settingsApi, settingsKeys } from "./api";
import { request } from "@/lib/http";
import type { ProviderProfile } from "./api";
import { ProviderEditor } from "./ProviderEditor";
import { ProviderUsage } from "./ProviderUsage";
import { ProviderRow } from "./ProviderRow";
import { SettingsForm } from "./SettingsForm";
import { AppearanceControl } from "./AppearanceControl";
import { DeveloperModeControl } from "./DeveloperModeControl";
import { useDeveloperMode } from "./developerMode";
import { SecuritySettings } from "./SecuritySettings";
import { IdentitySettings } from "./IdentitySettings";
import { OpenRouterSection } from "./OpenRouterSection";
import { VercelFreeModels } from "./FreeModels";
import "./settings.css";
import { MetricsPage } from "../metrics/MetricsPage";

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
      <Card variant="flush">
        <div className="settings-list">{children}</div>
      </Card>
    </section>
  );
}

export function SettingsPage() {
  const [params] = useSearchParams();
  const providersView = params.get("section") === "providers";
  const securityView = params.get("section") === "security";
  const metricsView = params.get("section") === "metrics";
  const developerMode = useDeveloperMode();
  const config = useQuery({
    queryKey: settingsKeys.config,
    queryFn: ({ signal }) => settingsApi.config(signal),
    enabled: !metricsView,
  });
  const profiles = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
    enabled: providersView,
  });
  const usage = useQuery({
    queryKey: settingsKeys.usage,
    queryFn: ({ signal }) => settingsApi.usage(signal),
    enabled:
      providersView &&
      !!profiles.data?.some(
        (p) =>
          p.auth_method === "oauth" &&
          ["openai", "anthropic"].includes(p.provider_kind),
      ),
    staleTime: 60_000,
    refetchInterval: providersView ? 60_000 : false,
  });
  // The workspace owns health polling; observe its shared result here.
  const health = useQuery({
    queryKey: ["health"],
    queryFn: ({ signal }) => request("/healthz", { signal }),
    enabled: false,
  });
  const [editing, setEditing] = useState<ProviderProfile | "new" | null>(null);
  const [addingKind, setAddingKind] = useState("openai");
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

  if (metricsView && ["quota", "usage"].includes(params.get("tab") || "")) {
    return <Navigate to="/settings?section=providers" replace />;
  }
  if (metricsView) return <MetricsPage />;

  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Settings",
        className: "settings-page",
        role: "region",
        tabIndex: 0,
      }}
    >
      <div className="settings-column">
        <PageHeading
          title={
            providersView ? "Providers" : securityView ? "Security" : "General"
          }
          subtitle={
            providersView
              ? "Connect providers for your agents"
              : securityView
                ? "Choose how agents use your system."
                : "Appearance, behavior and your local server connection."
          }
        >
          {providersView ? (
            <Button
              size="lg"
              type="button"
              onClick={() => {
                setAddingKind("openai");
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
                .filter(
                  (group) =>
                    group.items.length ||
                    group.label === "API keys and local models",
                )
                .map((group) => (
                  <SettingsGroup title={group.label} key={group.label}>
                    {group.items.map((profile) => (
                      <ProviderRow
                        key={profile.id}
                        profile={profile}
                        onEdit={() => setEditing(profile)}
                        usageConnected={
                          !usage.isError &&
                          usage.data?.some(
                            (s) =>
                              s.profileId === profile.id &&
                              s.status === "available",
                          )
                        }
                        nameSuffix={
                          profile.provider_kind === "vercel" ? (
                            <VercelFreeModels profile={profile} />
                          ) : undefined
                        }
                      >
                        {profile.auth_method === "oauth" &&
                          ["openai", "anthropic"].includes(
                            profile.provider_kind,
                          ) && (
                            <ProviderUsage
                              profileName={profile.name}
                              subscription={usage.data?.find(
                                (s) => s.profileId === profile.id,
                              )}
                              pending={usage.isPending}
                              error={usage.isError}
                              refreshing={usage.isFetching}
                              onRefresh={() => void usage.refetch()}
                            />
                          )}
                      </ProviderRow>
                    ))}
                    {group.label === "API keys and local models" && (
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
                    )}
                  </SettingsGroup>
                ))}
              <SettingsGroup title="Decision">
                <AsyncContent
                  pending={config.isPending}
                  error={config.error}
                  retry={() => config.refetch()}
                >
                  {config.data && <TypeSafeCredential config={config.data} />}
                </AsyncContent>
              </SettingsGroup>
              {profiles.data?.length ? (
                <p className="settings-footnote">
                  Connection tests send a short request and may use tokens.
                </p>
              ) : null}
            </div>
          ) : config.data && securityView ? (
            <div role="region" aria-label="Security settings">
              <SettingsGroup title="Approvals">
                <SecuritySettings config={config.data} />
              </SettingsGroup>
            </div>
          ) : config.data ? (
            <div role="region" aria-label="General settings">
              <SettingsGroup title="Local server">
                <div className="settings-row">
                  <div className="settings-row-content">
                    <p className="settings-row-name">Connection</p>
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
                      size="lg"
                      onClick={() => void health.refetch()}
                    >
                      Retry connection
                    </Button>
                  ) : null}
                </div>
                {developerMode && (
                  <div className="settings-row">
                    <span className="settings-row-name">Runtime home</span>
                    <span
                      className="settings-path"
                      title={config.data.data_dir}
                    >
                      {config.data.data_dir}
                    </span>
                  </div>
                )}
              </SettingsGroup>
              <SettingsGroup title="Primary Bot (Dino)">
                <IdentitySettings />
              </SettingsGroup>
              <SettingsGroup title="Appearance">
                <div className="settings-row settings-appearance-row">
                  <div className="settings-row-content">
                    <p className="settings-row-name">Theme</p>
                    <p className="settings-row-description">
                      Use your device setting or choose a theme.
                    </p>
                  </div>
                  <AppearanceControl />
                </div>
              </SettingsGroup>
              <SettingsGroup title="Developer">
                <div className="settings-row settings-appearance-row">
                  <div className="settings-row-content">
                    <p className="settings-row-name">Developer mode</p>
                    <p className="settings-row-description">
                      Show traces, context details, host activity and detailed
                      metrics in this browser.
                    </p>
                  </div>
                  <DeveloperModeControl />
                </div>
              </SettingsGroup>
              <div className="settings-group">
                <AutoCompactionSettings />
              </div>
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
