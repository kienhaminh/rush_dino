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
import { ErrorNotice } from "../../components/AsyncContent";
import { Modal } from "../../components/Modal";
import { ApiError } from "@/lib/http";
import { settingsApi, settingsKeys } from "./api";
import type {
  ProviderConnectionCheck,
  ProviderProfile,
  ProviderVerification,
} from "./api";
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
  children,
}: {
  profile: ProviderProfile;
  onEdit: () => void;
  menuItems?: ReactNode;
  nameSuffix?: ReactNode;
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
  const connected = check?.connected ?? false;
  const failedVerification =
    verification.isPending || connected || !check
      ? null
      : {
          message: check.message || RESTORED_FAILURE,
          model: check.model,
        };
  const state = verification.isPending
    ? "checking"
    : connected
      ? "connected"
      : check
        ? "failed"
        : "unchecked";
  const status = {
    checking: "Checking…",
    connected: "Connected",
    failed: "Connection failed",
    unchecked: "Not checked",
  }[state];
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
    <div className="settings-provider" role="group" aria-label={profile.name}>
      <div className="settings-row">
        <ProviderLogo kind={profile.provider_kind} size={20} />
        <div className="settings-row-content">
          <div className="flex flex-wrap items-center gap-2">
            <strong className="settings-row-name">{profile.name}</strong>
            {(state === "checking" || state === "connected") && (
              <ConnectionIndicator
                key={verification.submittedAt}
                checking={verification.isPending}
                fresh={verification.isSuccess && connected}
                title={
                  check
                    ? `Last checked ${new Date(check.checkedAt).toLocaleString()}. Test again to refresh.`
                    : undefined
                }
              />
            )}
          </div>
          <div className="settings-provider-detail">
            {(state === "failed" || state === "unchecked") && (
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
                {(state === "failed" || state === "unchecked") && (
                  <span aria-hidden="true">· </span>
                )}
                {catalog.data.length} models
              </span>
            )}
            {nameSuffix && (
              <span className="inline-flex items-center gap-2">
                {(catalog.data ||
                  state === "failed" ||
                  state === "unchecked") && <span aria-hidden="true">·</span>}
                {nameSuffix}
              </span>
            )}
          </div>
        </div>
        <div className="settings-provider-actions">
          <Button
            size="sm"
            type="button"
            variant="outline"
            aria-label={`Test connection for ${profile.name}`}
            disabled={verification.isPending}
            onClick={() => verification.mutate(profile)}
          >
            {verification.isPending ? "Testing…" : "Test"}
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
        className="settings-provider-feedback"
        role={verification.error ? "alert" : "status"}
        hidden={!feedback}
      >
        <AlertCircle aria-hidden="true" />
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
            {profile.auth_method === "oauth"
              ? "This removes the provider profile and its saved sign-in."
              : profile.auth_method === "none"
                ? "This removes the provider profile."
                : "This removes the provider profile and its saved API key."}
          </p>
          <ErrorNotice error={remove.error} />
        </Modal>
      ) : null}
    </div>
  );
}
