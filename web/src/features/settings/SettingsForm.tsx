import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { Config } from "./api";

export function SettingsForm({ config }: { config: Config }) {
  const client = useQueryClient();
  const mutation = useMutation({
    mutationFn: (form: FormData) => {
      const cap = (name: string) => {
        const value = String(form.get(name)).trim();
        return value === "" ? null : Number(value);
      };
      return settingsApi.saveConfig({
        log_level: String(form.get("log_level")),
        limits: {
          daily_usd_global: cap("globalCap"),
          daily_usd_per_project: cap("projectCap"),
          consecutive_failures_before_pause: Number(form.get("failureLimit")),
        },
      });
    },
    onSuccess: (updated) => {
      client.setQueryData(settingsKeys.config, updated);
    },
  });
  return (
    <form
      className="settings-form"
      onSubmit={(event) => {
        event.preventDefault();
        mutation.mutate(new FormData(event.currentTarget));
      }}
    >
      <div className="form-grid">
        <label className="field">
          Global daily spend cap (USD)
          <input
            name="globalCap"
            type="number"
            min="0"
            step="0.01"
            defaultValue={config.limits.daily_usd_global ?? ""}
            placeholder="Unlimited"
          />
        </label>
        <label className="field">
          Default project daily cap (USD)
          <input
            name="projectCap"
            type="number"
            min="0"
            step="0.01"
            defaultValue={config.limits.daily_usd_per_project ?? ""}
            placeholder="Unlimited"
          />
        </label>
        <label className="field">
          Failures before auto-pause
          <input
            name="failureLimit"
            type="number"
            min="1"
            required
            defaultValue={config.limits.consecutive_failures_before_pause}
          />
        </label>
        <label className="field">
          Log level
          <select name="log_level" defaultValue={config.log_level}>
            <option value="error">Error</option>
            <option value="warn">Warning</option>
            <option value="info">Info</option>
            <option value="debug">Debug</option>
            <option value="trace">Trace</option>
          </select>
        </label>
      </div>
      <ErrorNotice error={mutation.error} />
      <div className="actions">
        <button className="primary" disabled={mutation.isPending}>
          {mutation.isPending ? "Saving…" : "Save settings"}
        </button>
        {mutation.isSuccess ? (
          <span className="success-text" role="status">
            Settings saved.
          </span>
        ) : null}
      </div>
    </form>
  );
}
