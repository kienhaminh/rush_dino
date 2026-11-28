import { useMemo, useState } from "react";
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
  oversightLabel,
  type Agent,
  type AgentInput,
  type BotEffort,
  type OversightLevel,
} from "@/features/agents/api";
import { settingsApi, settingsKeys } from "@/features/settings/api";
import { ModelPicker, type ChatModelChoice } from "../composer/ModelPicker";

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

const oversightOptions = (
  ["hand_over", "review", "approve"] satisfies OversightLevel[]
).map((value) => ({ value, label: oversightLabel(value) }));

function findModelEfforts(
  models:
    | {
        id: string;
        reasoning_efforts?: (
          "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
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
}: {
  bot: Agent;
  disabled?: boolean;
}) {
  const client = useQueryClient();
  const [selectingModel, setSelectingModel] = useState(false);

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
    mutationFn: (
      patch: Pick<AgentInput, "profileId" | "model" | "effort" | "oversight">,
    ) =>
      agentsApi.create({
        name: bot.id,
        create: false,
        ...patch,
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
      if (bot.id === "main") {
        await client.invalidateQueries({ queryKey: agentKeys.main });
      }
    },
  });

  const locked =
    disabled || Boolean(bot.spaceOwner) || selectingModel || mutation.isPending;

  const choice: ChatModelChoice = bot.model
    ? {
        profileId: bot.profileId || activeProfileId,
        model: bot.model,
      }
    : null;

  const autoLabel = bot.resolvedModel ? `Auto (${bot.resolvedModel})` : "Auto";

  const handleModelChange = async (next: ChatModelChoice) => {
    if (!next) {
      mutation.mutate({ profileId: "", model: "" });
      return;
    }
    setSelectingModel(true);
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
    mutation.mutate({
      profileId: next.profileId,
      model: next.model,
      ...(dropEffort ? { effort: "" } : {}),
    });
    setSelectingModel(false);
  };

  const currentEffort = bot.effort || "default";
  const currentOversight =
    oversightOptions.find(({ value }) => value === bot.oversight)?.value ??
    (bot.id === "main" ? "hand_over" : "review");

  return (
    <>
      <div className="flex min-h-9 items-center justify-between gap-2 pr-1 pl-2 text-base">
        <span>Model</span>
        <ModelPicker
          profiles={profiles}
          choice={choice}
          onChange={(next) => void handleModelChange(next)}
          disabled={locked}
          autoLabel={autoLabel}
          autoDescription="Applies to the next turn. Auto uses the harness default model and connection."
          side="left"
        />
      </div>
      <div className="flex min-h-9 items-center justify-between gap-2 pr-1 pl-2 text-base">
        <span>Effort</span>
        <Select
          items={effortOptions.map((value) => ({
            value,
            label:
              effortUnsupported && value === "default"
                ? "Not supported"
                : EFFORT_LABELS[value],
          }))}
          value={effortUnsupported ? "default" : currentEffort}
          disabled={locked || effortUnsupported}
          onValueChange={(value) => {
            if (!value) return;
            mutation.mutate({
              effort: value === "default" ? "" : value,
            });
          }}
        >
          <SelectTrigger
            size="sm"
            aria-label={`Reasoning effort for ${bot.name}`}
            className="max-w-44 min-w-0"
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
      <div className="flex min-h-9 items-center justify-between gap-2 pr-1 pl-2 text-base">
        <span>Oversight</span>
        <Select
          items={oversightOptions}
          value={currentOversight}
          disabled={locked}
          onValueChange={(value) => {
            if (value) mutation.mutate({ oversight: value });
          }}
        >
          <SelectTrigger size="sm" aria-label={`Oversight for ${bot.name}`}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent side="left" align="start">
            <SelectGroup>
              {oversightOptions.map(({ value, label }) => (
                <SelectItem key={value} value={value}>
                  {label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
      </div>
      {disabled && (
        <p className="p-2 text-sm text-muted-foreground">
          Finish the current turn to change setup.
        </p>
      )}
      <ErrorNotice error={mutation.error} />
    </>
  );
}
