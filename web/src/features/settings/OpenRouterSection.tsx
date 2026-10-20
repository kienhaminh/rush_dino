import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";
import { ProviderLogo, ProviderRow } from "./ProviderRow";
import { OpenRouterSignIn } from "./OpenRouterSignIn";
import { useProviderModelChoice } from "./useProviderModelChoice";

function OpenRouterProfile({
  profile,
  onEdit,
}: {
  profile: ProviderProfile;
  onEdit: () => void;
}) {
  const client = useQueryClient();
  const models = useQuery({
    queryKey: settingsKeys.models(profile.id),
    queryFn: ({ signal }) => settingsApi.models(profile.id, signal),
    refetchInterval: 60_000,
  });
  const sync = useMutation({
    mutationFn: () => settingsApi.syncCatalog(profile.id),
    onSuccess: () =>
      client.invalidateQueries({ queryKey: settingsKeys.models(profile.id) }),
  });
  const { selection, selectedModel } = useProviderModelChoice(profile);
  const recentFree =
    models.data
      ?.filter((model) => {
        const meta = model.openrouter;
        const age = models.dataUpdatedAt / 1000 - (meta?.free_detected_at ?? 0);
        return (
          meta?.is_free && meta.free_detected_at && age >= 0 && age < 7 * 86400
        );
      })
      .sort(
        (a, b) =>
          Number(b.openrouter?.is_stealth) - Number(a.openrouter?.is_stealth) ||
          (b.openrouter?.free_detected_at ?? 0) -
            (a.openrouter?.free_detected_at ?? 0),
      ) ?? [];
  return (
    <>
      <ProviderRow
        profile={profile}
        onEdit={onEdit}
        menuItems={
          <DropdownMenuItem
            disabled={sync.isPending}
            onClick={() => sync.mutate()}
          >
            {sync.isPending ? "Syncing catalog…" : "Sync catalog"}
          </DropdownMenuItem>
        }
      >
        <div className="settings-provider-nested">
          <div className="pb-3">
            <p
              className="text-xs break-words text-muted-foreground"
              role="status"
            >
              {models.isPending
                ? "Loading catalog…"
                : models.data
                  ? `${sync.data?.source === "cached_catalog" ? "Cached catalog" : "Catalog"} · ${models.data.length} models`
                  : "Catalog unavailable"}
              {selectedModel ? ` · Chat: ${selectedModel}` : ""}
            </p>
            <ErrorNotice
              error={sync.error ?? models.error ?? selection.error}
            />
          </div>
          <div
            className="settings-free-models"
            role="region"
            aria-label={`New free models · ${profile.name}`}
          >
            <div className="settings-row">
              <div className="settings-row-content">
                <h3 className="settings-row-name">New free models</h3>
                <p className="settings-row-description text-secondary-foreground">
                  {recentFree.length
                    ? "Free models first detected within the last seven days."
                    : models.isPending
                      ? "Checking catalog…"
                      : models.isError
                        ? "Sync the catalog to check for new free models."
                        : "No new free models are listed. Automatic catalog scans continue while the server runs; this page refreshes the cached catalog every minute."}
                </p>
              </div>
            </div>
            {recentFree.map((model) => (
              <div key={model.id} className="settings-row">
                <div className="settings-row-content">
                  <p className="settings-row-name">{model.name || model.id}</p>
                  <div className="settings-free-model-tags">
                    <Badge>New</Badge>
                    <Badge variant="positive">Free</Badge>
                    {model.openrouter?.is_stealth ? (
                      <Badge
                        variant="secondary"
                        title="Stealth is a heuristic based on the model namespace or description; it does not verify model identity."
                      >
                        Stealth
                      </Badge>
                    ) : null}
                  </div>
                  <p className="settings-row-description settings-free-model-id">
                    {model.id}
                  </p>
                </div>
                <Button
                  variant="soft"
                  disabled={selection.isPending || selectedModel === model.id}
                  onClick={() => selection.mutate(model.id)}
                >
                  {selectedModel === model.id ? "Selected" : "Use model"}
                </Button>
              </div>
            ))}
          </div>
        </div>
      </ProviderRow>
    </>
  );
}

export function OpenRouterSection({
  profiles,
  onAdd,
  onEdit,
}: {
  profiles: ProviderProfile[];
  onAdd: () => void;
  onEdit: (profile: ProviderProfile) => void;
}) {
  const [signIn, setSignIn] = useState(false);
  return (
    <section className="settings-group" aria-label="OpenRouter">
      <h2 className="settings-group-title">OpenRouter</h2>
      <div className="settings-list">
        {profiles.map((profile) => (
          <OpenRouterProfile
            key={profile.id}
            profile={profile}
            onEdit={() => onEdit(profile)}
          />
        ))}
        <div className="settings-row settings-openrouter-add">
          {profiles.length ? null : <ProviderLogo kind="openrouter" />}
          <div className="settings-row-content">
            <p className="settings-row-name">
              {profiles.length ? "Add another profile" : "OpenRouter"}
            </p>
            {!profiles.length ? (
              <p className="settings-provider-detail">
                Sign in or add an API key to browse and use OpenRouter models.
              </p>
            ) : null}
          </div>
          <div className="settings-provider-actions">
            <Button
              variant={profiles.length ? "soft" : "tint"}
              onClick={() => setSignIn(true)}
            >
              Sign in with OpenRouter
            </Button>
            <Button variant="soft" onClick={onAdd}>
              Add profile
            </Button>
          </div>
        </div>
      </div>
      {profiles.length ? (
        <p className="settings-footnote">
          Catalog refreshes every minute. New labels last seven days; Stealth is
          inferred from model metadata.
        </p>
      ) : null}
      {signIn ? <OpenRouterSignIn onClose={() => setSignIn(false)} /> : null}
    </section>
  );
}
