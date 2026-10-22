import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { MoreHorizontal } from "lucide-react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
  DropdownMenuItem,
  DropdownMenuSeparator,
} from "@/components/ui/dropdown-menu";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";
import { ProviderLogo, ProviderRow } from "./ProviderRow";
import { OpenRouterSignIn } from "./OpenRouterSignIn";
import { useProviderModelChoice } from "./useProviderModelChoice";

function OpenRouterProfile({
  profile,
  onEdit,
  onSignIn,
  onAdd,
}: {
  profile: ProviderProfile;
  onEdit: () => void;
  onSignIn: () => void;
  onAdd: () => void;
}) {
  const [catalogOpen, setCatalogOpen] = useState(false);
  const catalogTrigger = useRef<HTMLButtonElement>(null);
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
  const freeLabel = `${recentFree.length} free ${recentFree.length === 1 ? "model" : "models"}`;
  return (
    <>
      <ProviderRow
        profile={profile}
        onEdit={onEdit}
        nameSuffix={
          <Badge
            variant={recentFree.length ? "positive" : "secondary"}
            className="cursor-pointer"
            render={
              <button
                ref={catalogTrigger}
                type="button"
                aria-haspopup="dialog"
                aria-label={`Free models for ${profile.name}`}
                disabled={models.isPending && !models.data}
                onClick={() => setCatalogOpen(true)}
              />
            }
          >
            {models.isPending
              ? "Loading…"
              : models.isError && !models.data
                ? "Unavailable"
                : freeLabel}
          </Badge>
        }
        menuItems={
          <>
            <DropdownMenuItem onClick={onSignIn}>
              Sign in with OpenRouter
            </DropdownMenuItem>
            <DropdownMenuItem onClick={onAdd}>Add profile</DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              disabled={sync.isPending}
              onClick={() => sync.mutate()}
            >
              {sync.isPending ? "Syncing catalog…" : "Sync catalog"}
            </DropdownMenuItem>
          </>
        }
      >
        {catalogOpen && (
          <Modal
            title={models.data ? freeLabel : "Free models"}
            onClose={() => setCatalogOpen(false)}
            finalFocus={catalogTrigger}
          >
            <ErrorNotice
              error={sync.error ?? models.error ?? selection.error}
            />
            <div className="pb-3">
              <p
                className="text-xs break-words text-muted-foreground"
                role="status"
              >
                {models.isPending
                  ? "Loading models…"
                  : models.data
                    ? `Total: ${models.data.length} models`
                    : "Models unavailable"}
                {selectedModel ? ` · Chat: ${selectedModel}` : ""}
              </p>
            </div>
            <div
              className="settings-free-models"
              role="region"
              aria-label={`New free models · ${profile.name}`}
            >
              <div className="settings-row">
                <div className="settings-row-content">
                  <h3 className="settings-row-name">New free models</h3>
                  <p className="settings-row-description">Last 7 days</p>
                </div>
              </div>
              {recentFree.map((model) => (
                <div key={model.id} className="settings-row">
                  <div className="settings-row-content">
                    <p className="settings-row-name">
                      {model.name || model.id}
                    </p>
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
          </Modal>
        )}
        {!catalogOpen && (sync.error || models.error || selection.error) && (
          <div className="settings-provider-nested">
            <ErrorNotice
              error={sync.error ?? models.error ?? selection.error}
            />
          </div>
        )}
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
    <section className="settings-openrouter" aria-label="OpenRouter">
      {profiles.map((profile) => (
        <OpenRouterProfile
          key={profile.id}
          profile={profile}
          onEdit={() => onEdit(profile)}
          onSignIn={() => setSignIn(true)}
          onAdd={onAdd}
        />
      ))}
      {!profiles.length && (
        <div className="settings-row settings-openrouter-add">
          <ProviderLogo kind="openrouter" />
          <div className="settings-row-content">
            <p className="settings-row-name">OpenRouter</p>
          </div>
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <Button
                  size="icon-sm"
                  variant="ghost"
                  aria-label="More actions for OpenRouter"
                />
              }
            >
              <MoreHorizontal />
            </DropdownMenuTrigger>
            <DropdownMenuContent>
              <DropdownMenuItem onClick={() => setSignIn(true)}>
                Sign in with OpenRouter
              </DropdownMenuItem>
              <DropdownMenuItem onClick={onAdd}>Add profile</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      )}

      {signIn ? <OpenRouterSignIn onClose={() => setSignIn(false)} /> : null}
    </section>
  );
}
