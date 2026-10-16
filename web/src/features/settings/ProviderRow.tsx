import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { ReactNode } from "react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ErrorNotice } from "../../components/AsyncContent";
import { providerConnectionSignature, settingsApi, settingsKeys } from "./api";
import type {
  ProviderConnectionCheck,
  ProviderProfile,
  ProviderVerification,
} from "./api";
import { ProviderModels } from "./ProviderModels";
import {
  readProviderConnectionCheck,
  saveProviderConnectionCheck,
} from "./connection-status";

const RESTORED_FAILURE =
  "The last connection test failed. Test connection again to see why.";

const isVerified = (check: ProviderVerification) =>
  check.ok && check.remoteVerified && check.verification === "verified";

export function ProviderRow({
  profile,
  onEdit,
  actions,
  children,
}: {
  profile: ProviderProfile;
  onEdit: () => void;
  actions?: ReactNode;
  children?: ReactNode;
}) {
  const [viewModels, setViewModels] = useState(false);
  const client = useQueryClient();
  const signature = providerConnectionSignature(profile);
  // Restoring a badge reads local metadata and never probes the provider.
  const lastCheck = useQuery<ProviderConnectionCheck | null>({
    queryKey: settingsKeys.connection(profile.id),
    queryFn: () => readProviderConnectionCheck(profile),
    staleTime: 0,
    retry: false,
    gcTime: Infinity,
  });
  const verification = useMutation({
    mutationFn: (testedProfile: ProviderProfile) =>
      settingsApi.testConnection(testedProfile.id),
    // A request that never reached the provider says nothing about it, so
    // only answered tests replace the saved status.
    onSuccess: async (result, testedProfile) => {
      const check = await saveProviderConnectionCheck(testedProfile, result);
      const queryKey = settingsKeys.connection(testedProfile.id);
      await client.cancelQueries({ queryKey });
      client.setQueryData(queryKey, check);
    },
  });
  const check = lastCheck.data?.signature === signature ? lastCheck.data : null;
  const connected = check ? isVerified(check) : false;
  // A restored check keeps only its status, so it explains itself generically.
  const failedVerification =
    verification.isPending || connected || !check
      ? null
      : {
          message: check.message || RESTORED_FAILURE,
          model: check.model,
        };
  const status = verification.isPending
    ? "Checking…"
    : connected
      ? "Connected"
      : check
        ? "Connection failed"
        : "Not checked";
  return (
    <div className="settings-provider" role="group" aria-label={profile.name}>
      <div className="settings-row">
        <div className="settings-row-content">
          <div className="settings-provider-heading">
            <strong className="settings-row-name">{profile.name}</strong>
            <Badge
              variant={check && !connected ? "destructive" : "outline"}
              className="settings-provider-status"
              data-state={
                verification.isPending
                  ? "checking"
                  : connected
                    ? "connected"
                    : check
                      ? "failed"
                      : "unchecked"
              }
              role="status"
              title={
                verification.isPending
                  ? "Testing the saved provider connection."
                  : check
                    ? `Last checked ${new Date(check.checkedAt).toLocaleString()}. Test again to refresh.`
                    : "Run Test connection to verify this provider."
              }
            >
              <span
                className="size-1.5 rounded-full bg-current"
                aria-hidden="true"
              />
              {status}
            </Badge>
          </div>
          <p className="settings-provider-detail">
            <span className="sr-only">Default model: </span>
            {profile.default_model}
          </p>
        </div>
        <div className="settings-provider-actions">
          <Button
            size="sm"
            type="button"
            variant="ghost"
            onClick={() => setViewModels(true)}
          >
            View models
          </Button>
          <Button
            size="sm"
            type="button"
            variant="secondary"
            disabled={verification.isPending}
            onClick={() => verification.mutate(profile)}
          >
            {verification.isPending ? "Testing…" : "Test connection"}
          </Button>
          <Button
            size="sm"
            type="button"
            variant="ghost"
            disabled={verification.isPending}
            onClick={() => {
              verification.reset();
              onEdit();
            }}
          >
            Edit
          </Button>
          {actions}
        </div>
      </div>
      <div
        className="settings-provider-feedback"
        hidden={!verification.error && !failedVerification}
      >
        <ErrorNotice error={verification.error} />
        {failedVerification ? (
          <Alert variant="destructive" role="status" className="py-2">
            <AlertDescription className="text-xs">
              {failedVerification.message}
              {failedVerification.model ? (
                <span className="mt-1 block text-muted-foreground">
                  Model: {failedVerification.model}
                </span>
              ) : null}
            </AlertDescription>
          </Alert>
        ) : null}
      </div>
      {children}
      {viewModels ? (
        <ProviderModels
          profile={profile}
          onClose={() => setViewModels(false)}
        />
      ) : null}
    </div>
  );
}
