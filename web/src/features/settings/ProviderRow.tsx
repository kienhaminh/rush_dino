import { useMutation } from "@tanstack/react-query";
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
    <div className="provider-row">
      <div className="list-line">
        <div>
          <strong>{profile.name}</strong>
          <p className="muted">
            {profile.provider_kind} · {profile.default_model} ·{" "}
            {profile.auth_method}
          </p>
        </div>
        <div className="actions">
          <button
            disabled={verification.isPending}
            onClick={() => verification.mutate()}
          >
            {verification.isPending ? "Checking…" : "Verify"}
          </button>
          <button onClick={onEdit}>Edit</button>
        </div>
      </div>
      <ErrorNotice error={verification.error} />
      {verification.data ? (
        <p
          className={verification.data.ok ? "success-text" : "error-text"}
          role="status"
        >
          {verification.data.message}
        </p>
      ) : null}
    </div>
  );
}
