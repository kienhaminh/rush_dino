import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { AsyncContent } from "../../components/AsyncContent";
import {
  DetailRow,
  DetailSection,
  PageHeading,
} from "../../components/PageHeading";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";
import { ProviderEditor } from "./ProviderEditor";
import { ProviderRow } from "./ProviderRow";
import { SettingsForm } from "./SettingsForm";
import { AppearanceControl } from "./AppearanceControl";

export function SettingsPage() {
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
    <div className="page">
      <PageHeading
        title="Settings"
        subtitle="Configure your local workspace and model providers."
      />
      <AsyncContent
        pending={config.isPending || profiles.isPending}
        error={config.error ?? profiles.error}
        retry={() => {
          void config.refetch();
          void profiles.refetch();
        }}
      >
        {config.data ? (
          <>
            <DetailSection title="Providers">
              <div className="section-actions">
                <p className="muted">Choose a provider per message in Main.</p>
                <button onClick={() => setEditing("new")}>
                  <Plus size={15} />
                  Add provider
                </button>
              </div>
              {profiles.data?.length ? (
                profiles.data.map((profile) => (
                  <ProviderRow
                    key={profile.id}
                    profile={profile}
                    onEdit={() => setEditing(profile)}
                  />
                ))
              ) : (
                <p className="muted">
                  No providers configured. Add Ollama or an API provider to
                  start chatting.
                </p>
              )}
            </DetailSection>
            <DetailSection title="Spend and runtime">
              <SettingsForm config={config.data} />
            </DetailSection>
            <DetailSection title="Appearance">
              <div className="list-line">
                <span>Light, dark, or follow the system</span>
                <AppearanceControl />
              </div>
            </DetailSection>
            <DetailSection title="Local server">
              <dl>
                <DetailRow
                  label="Address"
                  value={`${config.data.host}:${config.data.port}`}
                />
                <DetailRow label="Runtime home" value={config.data.data_dir} />
              </dl>
            </DetailSection>
          </>
        ) : null}
      </AsyncContent>
      {editing ? (
        <ProviderEditor
          profile={editing === "new" ? undefined : editing}
          onClose={() => setEditing(null)}
        />
      ) : null}
    </div>
  );
}
