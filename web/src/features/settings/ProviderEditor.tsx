import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";

const providerKinds = [
  { value: "ollama", label: "Ollama" },
  { value: "openai", label: "OpenAI" },
  { value: "openrouter", label: "OpenRouter" },
  { value: "anthropic", label: "Anthropic" },
  { value: "opencode", label: "OpenCode" },
  { value: "vercel", label: "Vercel AI Gateway" },
];

export function ProviderEditor({
  profile,
  initialKind = "ollama",
  onClose,
}: {
  profile?: ProviderProfile;
  initialKind?: string;
  onClose: () => void;
}) {
  const formId = useId();
  const client = useQueryClient();
  const [kind, setKind] = useState(profile?.provider_kind ?? initialKind);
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
        ...(baseUrl ? { base_url: baseUrl } : {}),
        ...(apiKey ? { api_key: apiKey } : {}),
      };
      return profile
        ? settingsApi.updateProfile(profile.id, input)
        : settingsApi.createProfile({ ...input, provider_kind: kind });
    },
    onSuccess: async () => {
      if (profile) {
        await client.cancelQueries({
          queryKey: settingsKeys.connection(profile.id),
        });
        client.setQueryData(settingsKeys.connection(profile.id), null);
      }
      await Promise.all([
        client.invalidateQueries({ queryKey: settingsKeys.profiles }),
        client.invalidateQueries({ queryKey: settingsKeys.usage }),
        profile
          ? client.invalidateQueries({
              queryKey: settingsKeys.models(profile.id),
            })
          : Promise.resolve(),
      ]);
      onClose();
    },
  });
  return (
    <Modal
      title={
        profile
          ? "Edit provider"
          : initialKind === "openrouter"
            ? "Add OpenRouter profile"
            : "Add provider"
      }
      busy={mutation.isPending}
      onClose={onClose}
      footer={
        <div className="flex flex-wrap justify-end gap-2">
          <Button
            size="lg"
            type="button"
            variant="outline"
            disabled={mutation.isPending}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button
            size="lg"
            type="submit"
            form={formId}
            disabled={mutation.isPending}
          >
            {mutation.isPending ? "Saving…" : "Save provider"}
          </Button>
        </div>
      }
    >
      <form
        id={formId}
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          mutation.mutate(new FormData(event.currentTarget));
        }}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="provider-name">Name</FieldLabel>
            <Input
              id="provider-name"
              name="name"
              defaultValue={
                profile?.name ??
                (initialKind === "openrouter" ? "OpenRouter" : "")
              }
              required
              autoFocus
            />
          </Field>
          <Field data-disabled={!!profile || undefined}>
            <FieldLabel htmlFor="provider-kind">Provider</FieldLabel>
            <Select
              items={providerKinds}
              value={kind}
              onValueChange={(value) => {
                if (typeof value === "string") setKind(value);
              }}
              disabled={!!profile}
            >
              <SelectTrigger id="provider-kind">
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup>
                  {providerKinds.map(({ value, label }) => (
                    <SelectItem key={value} value={value}>
                      {label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </Field>
          <Field>
            <FieldLabel htmlFor="provider-base-url">Base URL</FieldLabel>
            <Input
              id="provider-base-url"
              name="base_url"
              type="url"
              defaultValue={profile?.base_url ?? ""}
              placeholder={
                kind === "ollama"
                  ? "http://localhost:11434"
                  : kind === "opencode"
                    ? "https://opencode.ai/inference"
                    : kind === "openrouter"
                      ? "https://openrouter.ai/api/v1"
                      : kind === "vercel"
                        ? "https://ai-gateway.vercel.sh/v1"
                        : "Provider default"
              }
            />
            {kind === "opencode" ? (
              <FieldDescription>
                Blank uses OpenCode Zen. For an OpenCode Go subscription, enter
                https://opencode.ai/inference/go.
              </FieldDescription>
            ) : null}
          </Field>
          {kind !== "ollama" && profile?.auth_method !== "oauth" ? (
            <Field>
              <FieldLabel htmlFor="provider-api-key">API key</FieldLabel>
              <Input
                id="provider-api-key"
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
              <FieldDescription>Stored securely by RushDino.</FieldDescription>
            </Field>
          ) : null}
          {profile?.auth_method === "oauth" ? (
            <FieldDescription>
              This profile uses its existing OAuth connection.
            </FieldDescription>
          ) : null}
        </FieldGroup>
        <ErrorNotice error={mutation.error} />
      </form>
    </Modal>
  );
}
