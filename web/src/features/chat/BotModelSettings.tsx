import { useMemo } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { ErrorNotice } from "@/components/AsyncContent";
import {
  agentKeys,
  agentsApi,
  type Agent,
  type BotEffort,
} from "@/features/agents/api";
import { settingsApi, settingsKeys } from "@/features/settings/api";
import { ModelPicker, type ChatModelChoice } from "./ModelPicker";

const EFFORT_LABELS: Record<BotEffort | "default", string> = {
  default: "Default",
  off: "Off",
  minimal: "Minimal",
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra high",
  max: "Max",
  adaptive: "Adaptive",
};

const FALLBACK_EFFORTS: BotEffort[] = [
  "off",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
];

function findModelEfforts(
  models:
    | {
        id: string;
        reasoning_efforts?: (
          | "minimal"
          | "low"
          | "medium"
          | "high"
          | "xhigh"
          | "max"
        )[];
      }[]
    | undefined,
  modelId: string | null | undefined,
): BotEffort[] | null {
  if (!Array.isArray(models) || !modelId) return null;
  const entry = models.find((m) => m.id === modelId);
  if (!entry || !Array.isArray(entry.reasoning_efforts)) return null;
  if (entry.reasoning_efforts.length === 0) return [];
  return ["off", ...entry.reasoning_efforts];
}

export function BotModelSettings({
  bot,
  disabled = false,
  disabledReason,
}: {
  bot: Agent;
  disabled?: boolean;
  disabledReason?: string;
}) {
  const client = useQueryClient();
  const isSpaceOwned = Boolean(bot.spaceOwner);
  const locked = disabled || isSpaceOwned;

  const profilesQuery = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
    retry: false,
  });
  const profiles = Array.isArray(profilesQuery.data) ? profilesQuery.data : [];
  const activeProfileId =
    (bot.profileId && profiles.some((p) => p.id === bot.profileId)
      ? bot.profileId
      : profiles[0]?.id) ?? "";

  const modelsQuery = useQuery({
    queryKey: settingsKeys.models(activeProfileId),
    queryFn: ({ signal }) => settingsApi.models(activeProfileId, signal),
    enabled: Boolean(activeProfileId),
    retry: false,
  });

  const activeModelId = bot.model || bot.resolvedModel || undefined;
  const supportedEfforts = useMemo(
    () => findModelEfforts(modelsQuery.data, activeModelId),
    [modelsQuery.data, activeModelId],
  );
  const effortUnsupported =
    supportedEfforts !== null && supportedEfforts.length === 0;
  const effortOptions: (BotEffort | "default")[] = useMemo(() => {
    const base: (BotEffort | "default")[] = effortUnsupported
      ? ["default"]
      : ["default", ...(supportedEfforts ?? FALLBACK_EFFORTS)];
    if (
      bot.effort &&
      !base.includes(bot.effort as BotEffort) &&
      bot.effort in EFFORT_LABELS
    ) {
      base.push(bot.effort as BotEffort);
    }
    return base;
  }, [effortUnsupported, supportedEfforts, bot.effort]);

  const mutation = useMutation({
    mutationFn: (patch: {
      profileId?: string;
      model?: string;
      effort?: string;
    }) =>
      agentsApi.create({
        name: bot.id,
        profileId: patch.profileId,
        model: patch.model,
        effort: patch.effort,
        create: false,
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
      if (bot.id === "main") {
        await client.invalidateQueries({ queryKey: agentKeys.main });
      }
    },
  });

  const choice: ChatModelChoice = bot.model
    ? {
        profileId: bot.profileId || activeProfileId,
        model: bot.model,
      }
    : null;

  const autoLabel = bot.resolvedModel ? `Auto (${bot.resolvedModel})` : "Auto";

  const handleModelChange = async (next: ChatModelChoice) => {
    if (!next) {
      await mutation.mutateAsync({ profileId: "", model: "" });
      return;
    }
    let nextEfforts: BotEffort[] | null = null;
    try {
      const targetModels =
        next.profileId === activeProfileId && modelsQuery.data
          ? modelsQuery.data
          : await client.fetchQuery({
              queryKey: settingsKeys.models(next.profileId),
              queryFn: ({ signal }) =>
                settingsApi.models(next.profileId, signal),
            });
      nextEfforts = findModelEfforts(targetModels, next.model);
    } catch {
      /* Preserve current effort if catalog lookup is unavailable. */
    }
    const dropEffort =
      bot.effort &&
      nextEfforts !== null &&
      !nextEfforts.includes(bot.effort as BotEffort);
    await mutation.mutateAsync({
      profileId: next.profileId,
      model: next.model,
      ...(dropEffort ? { effort: "" } : {}),
    });
  };

  const currentEffort = bot.effort || "default";

  return (
    <div
      className="bot-panel-row"
      aria-label={`${bot.name} model and effort settings`}
    >
      <div className="flex flex-col gap-2">
        <div className="flex flex-col gap-1">
          <span className="bot-panel-label">Model</span>
          <ModelPicker
            profiles={profiles}
            choice={choice}
            onChange={(next) => void handleModelChange(next)}
            disabled={locked || mutation.isPending}
            triggerVariant="panel"
            autoLabel={autoLabel}
            autoDescription="Applies to the next turn. Auto uses the harness default model and connection."
            side="left"
          />
        </div>
        <div className="flex flex-col gap-1">
          <span className="bot-panel-label">Effort</span>
          <Select
            items={effortOptions.map((value) => ({
              value,
              label:
                effortUnsupported && value === "default"
                  ? "Not supported"
                  : EFFORT_LABELS[value],
            }))}
            value={effortUnsupported ? "default" : currentEffort}
            disabled={locked || mutation.isPending || effortUnsupported}
            onValueChange={(value) => {
              if (!value) return;
              void mutation.mutateAsync({
                effort: value === "default" ? "" : value,
              });
            }}
          >
            <SelectTrigger
              aria-label={`Reasoning effort for ${bot.name}`}
              className="w-full"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent side="left" align="start">
              <SelectGroup>
                {effortOptions.map((value) => (
                  <SelectItem key={value} value={value}>
                    {effortUnsupported && value === "default"
                      ? "Not supported"
                      : EFFORT_LABELS[value]}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
        </div>
        {disabled && disabledReason ? (
          <p className="text-xs text-muted-foreground">{disabledReason}</p>
        ) : null}
        <ErrorNotice error={mutation.error} />
      </div>
    </div>
  );
}
