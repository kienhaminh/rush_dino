import { ProviderLogo } from "@/components/ProviderLogo";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { ReactNode } from "react";
import {
  AlertCircle,
  MoreHorizontal,
  List,
  Pencil,
  LogIn,
  Trash2,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { ConnectionIndicator } from "@/components/ui/connection-indicator";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { ErrorNotice } from "@/components/AsyncContent";
import { Modal } from "@/components/Modal";
import { ApiError } from "@/lib/http";
import { settingsApi, settingsKeys } from "../api";
import type {
  ProviderConnectionCheck,
  ProviderProfile,
  ProviderVerification,
} from "../api";
import { ProviderModels } from "./ProviderModels";
import { ProviderSignIn } from "./ProviderSignIn";
import { canSignIn, isLegacyProfile } from "./subscriptionSignIn";

const RESTORED_FAILURE =
  "The last connection test failed. Test again to see why.";
const TRANSPORT_FAILURE =
  "Couldn't reach RushDino. Check that the server is running, then test again.";

const isVerified = (check: ProviderVerification) =>
  check.ok && check.remoteVerified && check.verification === "verified";

export function ProviderRow({
  profile,
  onEdit,
  menuItems,
  nameSuffix,
  usageConnected = false,
  children,
}: {
  profile: ProviderProfile;
  onEdit: () => void;
  menuItems?: ReactNode;
  nameSuffix?: ReactNode;
  usageConnected?: boolean;
  children?: ReactNode;
}) {
  const [viewModels, setViewModels] = useState(false);
  const [signingIn, setSigningIn] = useState(false);
  const [removing, setRemoving] = useState(false);
  const client = useQueryClient();
  const remove = useMutation({
    mutationFn: () => settingsApi.removeProfile(profile.id),
    onSuccess: async () => {
      client.removeQueries({ queryKey: settingsKeys.connection(profile.id) });
      client.removeQueries({ queryKey: settingsKeys.models(profile.id) });
      await Promise.all([
        client.invalidateQueries({ queryKey: settingsKeys.profiles }),
        client.invalidateQueries({ queryKey: settingsKeys.usage }),
        client.invalidateQueries({ queryKey: settingsKeys.config }),
      ]);
    },
  });
  // The server keeps the last test, so reading it never probes the provider.
  const lastCheck = useQuery<ProviderConnectionCheck | null>({
    queryKey: settingsKeys.connection(profile.id),
    queryFn: ({ signal }) => settingsApi.connection(profile.id, signal),
    staleTime: 0,
    retry: false,
  });
  const verification = useMutation({
    mutationFn: (testedProfile: ProviderProfile) =>
      settingsApi.testConnection(testedProfile.id),
    // The server records every answered test; show it without a refetch.
    onSuccess: async (result, testedProfile) => {
      const queryKey = settingsKeys.connection(testedProfile.id);
      await client.cancelQueries({ queryKey });
      client.setQueryData<ProviderConnectionCheck>(queryKey, {
        connected: isVerified(result),
        message: result.message,
        model: result.model,
        checkedAt: Date.now(),
      });
    },
  });
  // Gateways list their whole catalog; the free-model badge loads the same
  // query, so the count costs no extra request.
  const catalog = useQuery({
    queryKey: settingsKeys.models(profile.id),
    queryFn: ({ signal }) => settingsApi.models(profile.id, signal),
    enabled: ["openrouter", "vercel"].includes(profile.provider_kind),
    refetchInterval: 60_000,
  });
  const check = lastCheck.data ?? null;
  const modelPassed = check?.connected ?? false;
  const connected = usageConnected || modelPassed;
  const failedVerification =
    verification.isPending || modelPassed || !check
      ? null
      : {
          message: check.message || RESTORED_FAILURE,
          model: check.model,
        };
  const state = verification.isPending
    ? "checking"
    : check
      ? modelPassed
        ? "passed"
        : "failed"
      : "unchecked";
  const status = {
    checking: "Testing model…",
    passed: "Model test passed",
    failed: "Model test failed",
    unchecked: "Model not tested",
  }[state];
  const showStatus =
    state === "checking" ||
    state === "failed" ||
    (state === "unchecked" && !connected);
  // A test that never reached the server is about RushDino, not the provider.
  const feedback = verification.error
    ? verification.error instanceof ApiError
      ? verification.error.message
      : TRANSPORT_FAILURE
    : failedVerification
      ? failedVerification.model
        ? `${failedVerification.message} · Model: ${failedVerification.model}`
        : failedVerification.message
      : null;
  return (
    <div role="group" aria-label={profile.name}>
      <div className="flex min-h-14 min-w-0 items-center justify-between gap-3 py-3 max-sm:flex-wrap">
        <ProviderLogo kind={profile.provider_kind} size={20} />
        <div className="min-w-0 flex-1 max-sm:basis-[calc(100%-32px)]">
          <div className="flex flex-wrap items-center gap-2">
            <strong className="m-0 text-sm font-medium break-words">
              {profile.name}
            </strong>
            {(connected || verification.isPending) && (
              <ConnectionIndicator
                key={verification.submittedAt}
                checking={verification.isPending && !connected}
                fresh={verification.isSuccess && modelPassed}
                title={
                  usageConnected
                    ? "Subscription usage retrieved successfully."
                    : check
                      ? `Model last tested ${new Date(check.checkedAt).toLocaleString()}.`
                      : undefined
                }
              />
            )}
          </div>
          <div className="mt-0.5 flex flex-wrap items-center gap-2 text-xs break-words text-muted-foreground empty:hidden">
            {showStatus && (
              <span role="status">
                {state === "failed" ? (
                  <Badge variant="destructive">{status}</Badge>
                ) : (
                  status
                )}
              </span>
            )}
            {catalog.data && (
              <span>
                {showStatus && <span aria-hidden="true">· </span>}
                {catalog.data.length} models
              </span>
            )}
            {nameSuffix && (
              <span className="inline-flex items-center gap-2">
                {(catalog.data || showStatus) && (
                  <span aria-hidden="true">·</span>
                )}
                {nameSuffix}
              </span>
            )}
          </div>
        </div>
        <div className="flex flex-none flex-wrap items-center gap-1 max-sm:ml-8">
          <Button
            type="button"
            variant="secondary"
            aria-label={`Test model for ${profile.name}`}
            disabled={verification.isPending}
            onClick={() => verification.mutate(profile)}
          >
            {verification.isPending ? "Testing…" : "Test model"}
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <Button
                  size="icon-sm"
                  type="button"
                  variant="ghost"
                  aria-label={`More actions for ${profile.name}`}
                />
              }
            >
              <MoreHorizontal />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem onClick={() => setViewModels(true)}>
                <List size={16} strokeWidth={1.5} aria-hidden="true" />
                View models
              </DropdownMenuItem>
              <DropdownMenuItem
                disabled={verification.isPending}
                onClick={() => {
                  verification.reset();
                  onEdit();
                }}
              >
                <Pencil size={16} strokeWidth={1.5} aria-hidden="true" />
                Edit…
              </DropdownMenuItem>
              {canSignIn(profile) ? (
                <DropdownMenuItem
                  disabled={verification.isPending}
                  onClick={() => setSigningIn(true)}
                >
                  <LogIn size={16} strokeWidth={1.5} aria-hidden="true" />
                  Sign in again…
                </DropdownMenuItem>
              ) : null}
              {menuItems}
              {isLegacyProfile(profile) ? null : (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    variant="destructive"
                    onClick={() => setRemoving(true)}
                  >
                    <Trash2 size={16} strokeWidth={1.5} aria-hidden="true" />
                    Remove…
                  </DropdownMenuItem>
                </>
              )}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>
      <p
        className={
          feedback
            ? "m-0 flex items-start gap-2 pb-3 pl-8 text-xs break-words text-destructive"
            : "hidden"
        }
        role={verification.error ? "alert" : "status"}
        hidden={!feedback}
      >
        <AlertCircle className="mt-px size-3.5 flex-none" aria-hidden="true" />
        <span>{feedback}</span>
      </p>
      {children}
      {viewModels ? (
        <ProviderModels
          profile={profile}
          onClose={() => setViewModels(false)}
        />
      ) : null}
      {signingIn ? (
        <ProviderSignIn profile={profile} onClose={() => setSigningIn(false)} />
      ) : null}
      {removing ? (
        <Modal
          title={`Remove ${profile.name}?`}
          busy={remove.isPending}
          onClose={() => setRemoving(false)}
          footer={
            <div className="flex justify-end gap-2">
              <Button
                size="lg"
                variant="outline"
                disabled={remove.isPending}
                onClick={() => setRemoving(false)}
              >
                Cancel
              </Button>
              <Button
                size="lg"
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
            {profile.auth_method === "oauth"
              ? "This removes the provider profile and its saved sign-in."
              : "This removes the provider profile and its saved API key."}
          </p>
          <ErrorNotice error={remove.error} />
        </Modal>
      ) : null}
    </div>
  );
}
