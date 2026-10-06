import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";

export function ProviderEditor({
  profile,
  onClose,
}: {
  profile?: ProviderProfile;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const [kind, setKind] = useState(profile?.provider_kind ?? "ollama");
  const mutation = useMutation({
    mutationFn: (form: FormData) => {
      const baseUrl = String(form.get("base_url")).trim();
      const apiKey = String(form.get("api_key") ?? "").trim();
      const input = {
        name: String(form.get("name")).trim(),
        auth_method:
          profile?.auth_method === "oauth"
            ? "oauth"
            : kind === "ollama"
              ? "none"
              : "apikey",
        default_model: String(form.get("default_model")).trim(),
        ...(baseUrl ? { base_url: baseUrl } : {}),
        ...(apiKey ? { api_key: apiKey } : {}),
      };
      return profile
        ? settingsApi.updateProfile(profile.id, input)
        : settingsApi.createProfile({ ...input, provider_kind: kind });
    },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: settingsKeys.profiles });
      onClose();
    },
  });
  return (
    <Modal
      title={profile ? "Edit provider" : "Add provider"}
      busy={mutation.isPending}
      onClose={onClose}
    >
      <form
        onSubmit={(event) => {
          event.preventDefault();
          mutation.mutate(new FormData(event.currentTarget));
        }}
      >
        <label className="field">
          Name
          <input name="name" defaultValue={profile?.name} required autoFocus />
        </label>
        <label className="field">
          Provider
          <select
            value={kind}
            onChange={(event) => setKind(event.target.value)}
            disabled={!!profile}
          >
            <option value="ollama">Ollama</option>
            <option value="openai">OpenAI</option>
            <option value="openrouter">OpenRouter</option>
            <option value="anthropic">Anthropic</option>
          </select>
        </label>
        <label className="field">
          Default model
          <input
            name="default_model"
            defaultValue={profile?.default_model}
            required
            placeholder={kind === "ollama" ? "llama3.2" : "Model ID"}
          />
        </label>
        <label className="field">
          Base URL
          <input
            name="base_url"
            type="url"
            defaultValue={profile?.base_url ?? ""}
            placeholder={
              kind === "ollama" ? "http://localhost:11434" : "Provider default"
            }
          />
        </label>
        {kind !== "ollama" && profile?.auth_method !== "oauth" ? (
          <label className="field">
            API key
            <input
              name="api_key"
              type="password"
              autoComplete="new-password"
              required={!profile}
              placeholder={
                profile
                  ? "Leave blank to keep the existing key"
                  : "Provider API key"
              }
            />
            <small>Stored in credentials.toml on the local server.</small>
          </label>
        ) : null}
        {profile?.auth_method === "oauth" ? (
          <p className="muted">
            This profile uses its existing OAuth connection.
          </p>
        ) : null}
        <ErrorNotice error={mutation.error} />
        <div className="dialog-actions">
          <button type="button" disabled={mutation.isPending} onClick={onClose}>
            Cancel
          </button>
          <button className="primary" disabled={mutation.isPending}>
            {mutation.isPending ? "Saving…" : "Save provider"}
          </button>
        </div>
      </form>
    </Modal>
  );
}
