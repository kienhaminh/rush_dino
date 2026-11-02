import { ProviderLogo } from "@/components/ProviderLogo";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandLabel,
} from "@/components/ui/command";
import { useId, useState, type Ref } from "react";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { PopoverTitle, PopoverDescription } from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";
import {
  Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectGroup,
  SelectItem,
} from "@/components/ui/select";
import { QuietIcon } from "@/components/QuietIcon";
import { Badge } from "@/components/ui/badge";
import { Spinner } from "@/components/ui/spinner";
import { ErrorNotice } from "../../components/AsyncContent";
import type { AvailableModel, ProviderProfile } from "../settings/api";
import type { ReasoningEffort } from "./api";

export type ChatModelChoice = { profileId: string; model: string };

/** Whether a profile runs model ids its catalog cannot list, so one can be typed. */
const takesTypedModels = (profile: ProviderProfile) =>
  profile.provider_kind === "ollama" ||
  (["openai", "anthropic"].includes(profile.provider_kind) &&
    !!profile.base_url);

/**
 * The composer's model menu: profiles, then the shown profile's models. A
 * profile has no model of its own, so only picking a model saves a choice.
 */
export function ModelPicker({
  profiles,
  searchInputRef,
  activeProfile,
  onBrowse,
  models,
  model,
  loading,
  error,
  onRetry,
  disabled,
  onSelect,
  onManage,
  reasoning,
}: {
  profiles: ProviderProfile[];
  searchInputRef?: Ref<HTMLInputElement>;
  /** The profile whose models the menu shows. */
  activeProfile: ProviderProfile;
  /** Shows another profile's models without choosing one yet. */
  onBrowse: (profileId: string) => void;
  models: AvailableModel[];
  /** The chat's model when it is on the shown profile. */
  model: string | null;
  loading: boolean;
  error?: unknown;
  onRetry?: () => void;
  disabled: boolean;
  onSelect: (choice: ChatModelChoice) => void;
  onManage: () => void;
  reasoning?: {
    value: ReasoningEffort | "default";
    automatic: boolean;
    onChange: (value: ReasoningEffort | "default") => void;
  };
}) {
  const [search, setSearch] = useState("");
  const profileId = useId();
  const modelsLabelId = useId();
  const effortId = useId();
  const supportedEfforts =
    models.find((option) => option.id === model)?.reasoning_efforts ?? [];
  const effortOptions = [
    { value: "default", label: "Default" },
    { value: "minimal", label: "Minimal" },
    { value: "low", label: "Low" },
    { value: "medium", label: "Medium" },
    { value: "high", label: "High" },
    { value: "xhigh", label: "Extra high" },
    { value: "max", label: "Max" },
  ] as const;
  const availableEfforts = effortOptions.filter(
    (option) =>
      option.value === "default" || supportedEfforts.includes(option.value),
  );
  const pick = (next: string) =>
    onSelect({ profileId: activeProfile.id, model: next });
  const typed = search.trim();
  const offerTyped =
    takesTypedModels(activeProfile) &&
    !!typed &&
    !models.some((option) => option.id === typed);
  return (
    <>
      <PopoverTitle className="sr-only">Choose model</PopoverTitle>
      <FieldGroup spacing="none">
        <Field>
          <FieldLabel htmlFor={profileId}>Provider</FieldLabel>
          {profiles.length > 1 ? (
            <Select
              items={profiles.map((profile) => ({
                value: profile.id,
                label: profile.name,
              }))}
              value={activeProfile.id}
              disabled={disabled}
              onValueChange={(value) => {
                if (value) {
                  setSearch("");
                  onBrowse(value);
                }
              }}
            >
              <SelectTrigger
                id={profileId}
                aria-label="Provider"
                className="w-full"
              >
                <SelectValue>
                  <ProviderLogo kind={activeProfile.provider_kind} />
                  {activeProfile.name}
                </SelectValue>
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup density="comfortable">
                  {profiles.map((profile) => (
                    <SelectItem key={profile.id} value={profile.id}>
                      <ProviderLogo kind={profile.provider_kind} />
                      {profile.name}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          ) : (
            <div className="flex items-center gap-2">
              <ProviderLogo kind={activeProfile.provider_kind} />
              <PopoverDescription>{activeProfile.name}</PopoverDescription>
            </div>
          )}
        </Field>
      </FieldGroup>
      <Command
        variant="embedded"
        key={activeProfile.id}
        defaultValue={model === null ? undefined : `model ${model}`}
      >
        <CommandInput
          ref={searchInputRef}
          aria-label="Search models"
          placeholder={
            takesTypedModels(activeProfile)
              ? "Search or type a model ID…"
              : "Search models…"
          }
          value={search}
          onValueChange={setSearch}
        />
        <CommandLabel id={modelsLabelId}>Models</CommandLabel>
        <CommandList scrollArea aria-labelledby={modelsLabelId}>
          {!loading && !error && (
            <CommandEmpty>No matching model.</CommandEmpty>
          )}
          <CommandGroup aria-label="Models">
            {offerTyped && (
              <CommandItem
                value={`typed ${typed}`}
                keywords={[typed]}
                disabled={disabled}
                onSelect={() => pick(typed)}
              >
                <QuietIcon name="plus" />
                <span className="truncate">Use “{typed}”</span>
              </CommandItem>
            )}
            {models.map((option) => (
              <CommandItem
                key={option.id}
                value={`model ${option.id}`}
                keywords={[option.name || option.id, option.id]}
                data-checked={option.id === model}
                disabled={disabled}
                onSelect={() => pick(option.id)}
              >
                <span className="min-w-0 flex-1 truncate" title={option.id}>
                  {option.name || option.id}
                </span>
                {option.is_free && <Badge variant="secondary">Free</Badge>}
              </CommandItem>
            ))}
          </CommandGroup>
        </CommandList>
      </Command>
      {loading && (
        <div role="status" className="flex items-center gap-2">
          <Spinner />
          <PopoverDescription>Loading models…</PopoverDescription>
        </div>
      )}
      {!!error && (
        <div className="flex flex-col gap-2">
          <ErrorNotice error={error} />
          {onRetry && (
            <Button
              variant="outline"
              size="sm"
              onClick={onRetry}
              disabled={disabled}
            >
              <QuietIcon name="refresh" data-icon="inline-start" />
              Retry loading models
            </Button>
          )}
        </div>
      )}
      <Separator />
      {reasoning && supportedEfforts.length > 0 && (
        <FieldGroup spacing="none">
          <Field>
            <FieldLabel htmlFor={reasoning.automatic ? undefined : effortId}>
              Reasoning effort
            </FieldLabel>
            {reasoning.automatic ? (
              <PopoverDescription>
                Chosen automatically with the model.
              </PopoverDescription>
            ) : (
              <Select
                items={availableEfforts}
                value={
                  availableEfforts.some(
                    (option) => option.value === reasoning.value,
                  )
                    ? reasoning.value
                    : "default"
                }
                disabled={disabled}
                onValueChange={(value) => {
                  const option = availableEfforts.find(
                    (option) => option.value === value,
                  );
                  if (option) reasoning.onChange(option.value);
                }}
              >
                <SelectTrigger
                  id={effortId}
                  aria-label="Reasoning effort"
                  className="w-full"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent align="start" alignItemWithTrigger={false}>
                  <SelectGroup density="comfortable">
                    {availableEfforts.map((option) => (
                      <SelectItem key={option.value} value={option.value}>
                        {option.label}
                      </SelectItem>
                    ))}
                  </SelectGroup>
                </SelectContent>
              </Select>
            )}
          </Field>
        </FieldGroup>
      )}
      <Button variant="ghost" size="row" onClick={onManage}>
        <QuietIcon name="settings" data-icon="inline-start" />
        Manage providers…
      </Button>
    </>
  );
}
