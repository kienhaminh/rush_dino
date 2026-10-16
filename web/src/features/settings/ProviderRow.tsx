import { useMutation } from "@tanstack/react-query";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi } from "./api";
import type { ProviderProfile } from "./api";
export function ProviderRow({
  profile,
  onEdit,
}: {
  profile: ProviderProfile;
  onEdit: () => void;
}) {
  const verification = useMutation({
    mutationFn: () => settingsApi.verifyProfile(profile.id),
  });
  return (
    <div className="flex flex-col gap-2 px-4 py-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <strong className="text-sm font-medium">{profile.name}</strong>
          <p className="truncate text-xs text-muted-foreground">
            {profile.provider_kind} · {profile.default_model} ·{" "}
            {profile.auth_method}
          </p>
        </div>
        <div className="flex shrink-0 flex-wrap gap-2">
          <Button
            className="h-7 px-2 text-xs"
            size="sm"
            type="button"
            variant="outline"
            disabled={verification.isPending}
            onClick={() => verification.mutate()}
          >
            {verification.isPending ? "Checking catalog…" : "Check catalog"}
          </Button>
          <Button
            className="h-7 px-2 text-xs"
            size="sm"
            type="button"
            variant="outline"
            onClick={onEdit}
          >
            Edit
          </Button>
        </div>
      </div>
      <ErrorNotice error={verification.error} />
      {verification.data ? (
        <Alert
          variant={
            verification.data.verification === "not_performed" ||
            verification.data.ok
              ? "default"
              : "destructive"
          }
          role="status"
          className="py-2"
        >
          <AlertDescription className="text-xs">
            {verification.data.verification === "not_performed"
              ? "Catalog information only. "
              : null}
            {verification.data.message}
          </AlertDescription>
        </Alert>
      ) : null}
    </div>
  );
}
