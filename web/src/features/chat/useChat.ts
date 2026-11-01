import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { chatApi, chatKeys } from "./api";
import { settingsApi, settingsKeys } from "../settings/api";

export function useChat() {
  const client = useQueryClient();
  const conversation = useQuery({
    queryKey: chatKeys.conversation,
    queryFn: ({ signal }) => chatApi.conversation(signal),
    refetchInterval: (query) => (query.state.data?.activeRun ? 1000 : 3000),
  });
  const profiles = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
    refetchInterval: 3000,
  });
  const config = useQuery({
    queryKey: settingsKeys.config,
    queryFn: ({ signal }) => settingsApi.config(signal),
    refetchInterval: 3000,
  });
  const saveModelChoice = useMutation({
    mutationFn: settingsApi.saveChatModelChoice,
    onSuccess: async (saved) => {
      await client.cancelQueries({ queryKey: settingsKeys.config });
      client.setQueryData(settingsKeys.config, saved);
    },
  });
  const runs = useQuery({
    queryKey: chatKeys.runs,
    queryFn: ({ signal }) => chatApi.runs(signal),
    refetchInterval: 3000,
  });
  const refresh = async () => {
    await Promise.all([
      client.invalidateQueries({ queryKey: chatKeys.conversation }),
      client.invalidateQueries({ queryKey: chatKeys.runs }),
    ]);
  };
  const submit = useMutation({
    mutationFn: chatApi.submit,
    onSuccess: refresh,
  });
  const abort = useMutation({ mutationFn: chatApi.abort, onSuccess: refresh });
  return {
    conversation,
    profiles,
    config,
    saveModelChoice,
    runs,
    submit,
    abort,
  };
}
