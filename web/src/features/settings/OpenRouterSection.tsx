import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenuItem,
  DropdownMenuSeparator,
} from "@/components/ui/dropdown-menu";
import { ErrorNotice } from "../../components/AsyncContent";
import { Modal } from "../../components/Modal";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";
import { clearProviderConnectionCheck } from "./connection-status";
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
  const [removing, setRemoving] = useState(false);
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
  const remove = useMutation({
    mutationFn: () => settingsApi.removeProfile(profile.id),
    onSuccess: async () => {
      clearProviderConnectionCheck(profile.id);
      client.removeQueries({ queryKey: settingsKeys.connection(profile.id) });
      client.removeQueries({ queryKey: settingsKeys.models(profile.id) });
      await Promise.all([
        client.invalidateQueries({ queryKey: settingsKeys.profiles }),
        client.invalidateQueries({ queryKey: settingsKeys.config }),
      ]);
    },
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
          <>
            <DropdownMenuItem
              disabled={sync.isPending}
              onClick={() => sync.mutate()}
            >
              {sync.isPending ? "Syncing catalog…" : "Sync catalog"}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              variant="destructive"
              onClick={() => setRemoving(true)}
            >
              Remove…
            </DropdownMenuItem>
          </>
        }
      >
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
          <ErrorNotice error={sync.error ?? models.error ?? selection.error} />
          <div
            className="mt-4 flex flex-col gap-2"
            role="region"
            aria-label={`New free models · ${profile.name}`}
          >
            <h3 className="text-xs font-medium">New free models</h3>
            {recentFree.length ? (
              recentFree.map((model) => (
                <div
                  key={model.id}
                  className="flex min-w-0 items-center justify-between gap-3 py-1.5"
                >
                  <div className="min-w-0">
                    <p className="text-sm break-words">
                      {model.name || model.id}
                    </p>
                    <div className="mt-1 flex flex-wrap gap-1">
                      <Badge variant="secondary">New</Badge>
                      <Badge variant="outline">Free</Badge>
                      {model.openrouter?.is_stealth ? (
                        <Badge
                          variant="outline"
                          title="Inferred from the model name or description"
                        >
                          Stealth
                        </Badge>
                      ) : null}
                    </div>
                  </div>
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={selection.isPending || selectedModel === model.id}
                    onClick={() => selection.mutate(model.id)}
                  >
                    {selectedModel === model.id ? "Selected" : "Use model"}
                  </Button>
                </div>
              ))
            ) : (
              <p className="text-xs text-muted-foreground">
                {models.isPending
                  ? "Checking catalog…"
                  : models.isError
                    ? "Sync the catalog to check for new free models."
                    : "No new free models in the last seven days."}
              </p>
            )}
          </div>
        </div>
      </ProviderRow>
      {removing ? (
        <Modal
          title={`Remove ${profile.name}?`}
          busy={remove.isPending}
          onClose={() => setRemoving(false)}
          footer={
            <div className="flex justify-end gap-2">
              <Button
                variant="outline"
                disabled={remove.isPending}
                onClick={() => setRemoving(false)}
              >
                Cancel
              </Button>
              <Button
                variant="destructive"
                disabled={remove.isPending}
                onClick={() => remove.mutate()}
              >
                {remove.isPending ? "Removing…" : "Remove profile"}
              </Button>
            </div>
          }
        >
          <p className="text-sm text-muted-foreground">
            This removes the provider profile and its saved API key.
          </p>
          <ErrorNotice error={remove.error} />
        </Modal>
      ) : null}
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
              size="sm"
              variant="secondary"
              onClick={() => setSignIn(true)}
            >
              Sign in with OpenRouter
            </Button>
            <Button size="sm" variant="ghost" onClick={onAdd}>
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
