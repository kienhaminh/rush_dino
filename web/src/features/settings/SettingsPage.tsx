import { AutoCompactionSettings } from "./general/AutoCompactionSettings";
import { TypeSafeCredential } from "./credentials/TypeSafeCredential";
import { useState } from "react";
import { Navigate, useSearchParams } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { AsyncContent } from "@/components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import { request } from "@/lib/http";
import type { ProviderProfile } from "./api";
import { ProviderEditor } from "./providers/ProviderEditor";
import { ProviderUsage } from "./providers/ProviderUsage";
import { ProviderRow } from "./providers/ProviderRow";
import { SettingsForm } from "./general/SettingsForm";
import { SettingsGroup } from "./SettingsGroup";
import { AppearanceControl } from "./general/AppearanceControl";
import { DeveloperModeControl } from "./general/DeveloperModeControl";
import { useDeveloperMode } from "@/lib/developerMode";
import { SecuritySettings } from "./security/SecuritySettings";
import { LocalClisSection } from "./providers/LocalClisSection";
import { ConnectorsSection } from "./general/ConnectorsSection";
import { OpenRouterSection } from "./providers/OpenRouterSection";
import { VercelFreeModels } from "./providers/FreeModels";
import { MetricsPage } from "../metrics/MetricsPage";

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
      <div className="mx-auto flex w-full max-w-[640px] flex-col gap-6">
        <header className="flex min-h-8 flex-wrap items-center justify-between gap-4">
          <h1 className="m-0 text-2xl font-semibold tracking-tight">
            {providersView
              ? "Providers"
              : securityView
                ? "Security"
                : "General"}
          </h1>
          {providersView ? (
            <Button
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
        </header>
        <AsyncContent
          pending={providersView ? profiles.isPending : config.isPending}
          error={providersView ? profiles.error : config.error}
          retry={() => (providersView ? profiles.refetch() : config.refetch())}
        >
          {providersView ? (
            <div
              className="flex flex-col gap-6"
              role="region"
              aria-label="Provider settings"
            >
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
                <p className="m-0 px-0.5 text-xs text-subtle-foreground">
                  Connection tests send a short request and may use tokens.
                </p>
              ) : null}
            </div>
          ) : config.data && securityView ? (
            <div
              className="flex flex-col gap-6"
              role="region"
              aria-label="Security settings"
            >
              <SettingsGroup title="Approvals">
                <SecuritySettings config={config.data} />
              </SettingsGroup>
            </div>
          ) : config.data ? (
            <div
              className="flex flex-col gap-6"
              role="region"
              aria-label="General settings"
            >
              <SettingsGroup title="Local server">
                <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3">
                  <div className="min-w-0 flex-1">
                    <p className="m-0 text-sm font-medium break-words">
                      Connection
                    </p>
                    <div className="mt-0.5 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                      <span
                        className="inline-flex flex-none items-center gap-2 text-xs text-muted-foreground"
                        data-state={connection.toLowerCase()}
                        role="status"
                      >
                        <i
                          className={
                            connection === "Connected"
                              ? "size-1.5 flex-none rounded-full bg-success-fill"
                              : connection === "Disconnected"
                                ? "size-1.5 flex-none rounded-full bg-destructive"
                                : "size-1.5 flex-none rounded-full bg-icon"
                          }
                          aria-hidden="true"
                        />
                        {connection}
                      </span>
                      <span className="font-mono text-xs break-words text-muted-foreground">
                        {config.data.host}:{config.data.port}
                      </span>
                    </div>
                  </div>
                  {health.isError ? (
                    <Button
                      variant="secondary"
                      onClick={() => void health.refetch()}
                    >
                      Retry connection
                    </Button>
                  ) : null}
                </div>
                {developerMode && (
                  <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3">
                    <span className="m-0 text-sm font-medium break-words">
                      Runtime home
                    </span>
                    <span
                      className="max-w-[70%] truncate text-right font-mono text-xs text-muted-foreground max-md:max-w-[60%]"
                      title={config.data.data_dir}
                    >
                      {config.data.data_dir}
                    </span>
                  </div>
                )}
              </SettingsGroup>
              <ConnectorsSection />
              <LocalClisSection />
              <SettingsGroup title="Appearance">
                <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:flex-wrap max-md:gap-3">
                  <div className="min-w-0 flex-1 max-md:basis-full">
                    <p className="m-0 text-sm font-medium break-words">Theme</p>
                    <p className="mt-0.5 max-w-[470px] text-xs text-muted-foreground">
                      Use your device setting or choose a theme.
                    </p>
                  </div>
                  <AppearanceControl />
                </div>
              </SettingsGroup>
              <SettingsGroup title="Developer">
                <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3">
                  <div className="min-w-0 flex-1">
                    <p className="m-0 text-sm font-medium break-words">
                      Developer mode
                    </p>
                    <p className="mt-0.5 max-w-[470px] text-xs text-muted-foreground">
                      Show traces, context details, host activity and detailed
                      metrics in this browser.
                    </p>
                  </div>
                  <DeveloperModeControl />
                </div>
              </SettingsGroup>
              <AutoCompactionSettings />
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
