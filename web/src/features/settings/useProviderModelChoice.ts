import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";

export function useProviderModelChoice(profile: ProviderProfile) {
  const client = useQueryClient();
  const config = useQuery({
    queryKey: settingsKeys.config,
    queryFn: ({ signal }) => settingsApi.config(signal),
    enabled: ["openrouter", "vercel"].includes(profile.provider_kind),
  });
  const selection = useMutation({
    mutationFn: (model: string | null) =>
      settingsApi.saveChatModelChoice({ profile_id: profile.id, model }),
    onSuccess: async (saved) => {
      await client.cancelQueries({ queryKey: settingsKeys.config });
      client.setQueryData(settingsKeys.config, saved);
    },
  });
  const choice = config.data?.chat_model_choice;
  return {
    selection,
    followsDefault: choice?.profile_id === profile.id && choice.model === null,
    selectedModel:
      choice?.profile_id === profile.id
        ? (choice.model ?? profile.default_model)
        : null,
  };
}
