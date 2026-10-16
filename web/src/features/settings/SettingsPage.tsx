import { useState } from "react";
import type { ReactNode } from "react";
import { useSearchParams } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Card, CardHeader, CardTitle, CardContent } from "@/components/ui/card";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { AsyncContent, EmptyState } from "../../components/AsyncContent";
import { DetailRow, PageHeading } from "../../components/PageHeading";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";
import { ProviderEditor } from "./ProviderEditor";
import { ProviderRow } from "./ProviderRow";
import { SettingsForm } from "./SettingsForm";
import { ModelSelectionControl } from "./ModelSelectionControl";
import { AppearanceControl } from "./AppearanceControl";
import { IdentitySettings } from "./IdentitySettings";

function SettingsGroup({
  title,
  children,
}: {
  title: string;
  children: ReactNode;
}) {
  return (
    <Card className="settings-group">
      <CardHeader>
        <CardTitle>
          <h2>{title}</h2>
        </CardTitle>
      </CardHeader>
      <CardContent className="p-0">{children}</CardContent>
    </Card>
  );
}

export function SettingsPage() {
  const [params, setParams] = useSearchParams();
  const providersView = params.get("section") === "providers";
  const config = useQuery({
    queryKey: settingsKeys.config,
    queryFn: ({ signal }) => settingsApi.config(signal),
  });
  const profiles = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
  });
  const [editing, setEditing] = useState<ProviderProfile | "new" | null>(null);
  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Settings",
        className: "page settings-page",
        role: "region",
      }}
    >
      <div className="settings-column">
        <PageHeading
          title={providersView ? "Providers" : "General"}
          subtitle={
            providersView
              ? "Manage the AI providers available to your workspace."
              : "Appearance, runtime and your local server connection."
          }
        >
          {providersView ? (
            <Button type="button" onClick={() => setEditing("new")}>
              <Plus data-icon="inline-start" />
              Add provider
            </Button>
          ) : null}
        </PageHeading>
        <AsyncContent
          pending={config.isPending || profiles.isPending}
          error={config.error ?? profiles.error}
          retry={() => {
            void config.refetch();
            void profiles.refetch();
          }}
        >
          {config.data ? (
            <Tabs
              className="flex flex-col gap-5"
              value={providersView ? "providers" : "general"}
              onValueChange={(value) => {
                setParams((current) => {
                  const next = new URLSearchParams(current);
                  if (value === "providers") {
                    next.set("section", "providers");
                  } else {
                    next.delete("section");
                  }
                  return next;
                });
              }}
            >
              <TabsList
                aria-label="Settings sections"
                className="settings-section-tabs h-8 md:hidden"
              >
                <TabsTrigger className="text-sm" value="general">
                  General
                </TabsTrigger>
                <TabsTrigger className="text-sm" value="providers">
                  Providers
                </TabsTrigger>
              </TabsList>
              <TabsContent value="providers" className="flex flex-col gap-6">
                <p className="text-sm text-muted-foreground">
                  Choose a provider and model for each message in Dino.
                </p>
                {[
                  {
                    label: "Subscriptions",
                    items:
                      profiles.data?.filter(
                        (profile) => profile.auth_method === "oauth",
                      ) ?? [],
                  },
                  {
                    label: "API keys and local models",
                    items:
                      profiles.data?.filter(
                        (profile) => profile.auth_method !== "oauth",
                      ) ?? [],
                  },
                ]
                  .filter((group) => group.items.length)
                  .map((group) => (
                    <SettingsGroup title={group.label} key={group.label}>
                      <div className="divide-y divide-border">
                        {group.items.map((profile) => (
                          <ProviderRow
                            key={profile.id}
                            profile={profile}
                            onEdit={() => setEditing(profile)}
                          />
                        ))}
                      </div>
                    </SettingsGroup>
                  ))}
                {!profiles.data?.length && (
                  <EmptyState
                    title="No providers configured"
                    description="Add Ollama or an API provider to start chatting."
                  >
                    <Button
                      variant="outline"
                      type="button"
                      onClick={() => setEditing("new")}
                    >
                      <Plus data-icon="inline-start" />
                      Add provider
                    </Button>
                  </EmptyState>
                )}
              </TabsContent>
              <TabsContent value="general" className="flex flex-col gap-6">
                <SettingsGroup title="Appearance">
                  <div className="settings-control-row">
                    <div>
                      <strong className="font-medium">Theme</strong>
                      <p className="text-xs text-muted-foreground">
                        Light, dark, or follow the system.
                      </p>
                    </div>
                    <AppearanceControl />
                  </div>
                </SettingsGroup>
                <SettingsGroup title="Identity">
                  <IdentitySettings />
                </SettingsGroup>
                <SettingsGroup title="Models">
                  <ModelSelectionControl config={config.data} />
                </SettingsGroup>
                <SettingsGroup title="Runtime">
                  <SettingsForm config={config.data} />
                </SettingsGroup>
                <SettingsGroup title="Local server">
                  <dl className="divide-y divide-border px-4">
                    <DetailRow
                      label="Address"
                      value={`${config.data.host}:${config.data.port}`}
                    />
                    <DetailRow
                      label="Runtime home"
                      value={config.data.data_dir}
                    />
                  </dl>
                </SettingsGroup>
              </TabsContent>
            </Tabs>
          ) : null}
        </AsyncContent>
        {editing ? (
          <ProviderEditor
            profile={editing === "new" ? undefined : editing}
            onClose={() => setEditing(null)}
          />
        ) : null}
      </div>
    </ScrollArea>
  );
}
