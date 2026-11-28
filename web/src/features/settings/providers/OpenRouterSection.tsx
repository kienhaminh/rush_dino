import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { MoreHorizontal, LogIn, Plus, RefreshCw } from "lucide-react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
  DropdownMenuItem,
  DropdownMenuSeparator,
} from "@/components/ui/dropdown-menu";
import { ErrorNotice } from "@/components/AsyncContent";
import { settingsApi, settingsKeys } from "../api";
import type { ProviderProfile } from "../api";
import { ProviderRow } from "./ProviderRow";
import { ProviderLogo } from "@/components/ProviderLogo";
import { OpenRouterSignIn } from "./OpenRouterSignIn";
import { FreeModels, NewTag } from "./FreeModels";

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
        nameSuffix={
          <FreeModels
            profile={profile}
            models={models}
            free={recentFree}
            error={sync.error}
            tags={(model) => (
              <>
                <NewTag
                  since={model.openrouter?.free_detected_at}
                  now={models.dataUpdatedAt / 1000}
                />
                <Badge variant="positive">Free</Badge>
                {model.openrouter?.is_stealth ? (
                  <Badge
                    variant="secondary"
                    title="Stealth is a heuristic based on the model namespace or description; it does not verify model identity."
                  >
                    Stealth
                  </Badge>
                ) : null}
              </>
            )}
          />
        }
        menuItems={
          <>
            <DropdownMenuItem onClick={onSignIn}>
              <LogIn size={16} strokeWidth={1.5} aria-hidden="true" />
              Sign in with OpenRouter
            </DropdownMenuItem>
            <DropdownMenuItem onClick={onAdd}>
              <Plus size={16} strokeWidth={1.5} aria-hidden="true" />
              Add profile
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              disabled={sync.isPending}
              onClick={() => sync.mutate()}
            >
              <RefreshCw size={16} strokeWidth={1.5} aria-hidden="true" />
              {sync.isPending ? "Syncing catalog…" : "Sync catalog"}
            </DropdownMenuItem>
          </>
        }
      >
        {(sync.error || models.error) && (
          <div className="pb-3 pl-8">
            <ErrorNotice error={sync.error ?? models.error} />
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
    <section aria-label="OpenRouter">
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
        <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3">
          <ProviderLogo kind="openrouter" size={20} />
          <div className="min-w-0 flex-1">
            <p className="m-0 text-sm font-medium break-words">OpenRouter</p>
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
            <DropdownMenuContent align="end">
              <DropdownMenuItem onClick={() => setSignIn(true)}>
                <LogIn size={16} strokeWidth={1.5} aria-hidden="true" />
                Sign in with OpenRouter
              </DropdownMenuItem>
              <DropdownMenuItem onClick={onAdd}>
                <Plus size={16} strokeWidth={1.5} aria-hidden="true" />
                Add profile
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      )}

      {signIn ? <OpenRouterSignIn onClose={() => setSignIn(false)} /> : null}
    </section>
  );
}
