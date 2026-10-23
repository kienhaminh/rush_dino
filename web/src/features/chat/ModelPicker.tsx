import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
} from "@/components/ui/command";
import { useState } from "react";
import { QuietIcon } from "@/components/QuietIcon";
import { Spinner } from "@/components/ui/spinner";
import { ErrorNotice } from "../../components/AsyncContent";
import type { AvailableModel, ProviderProfile } from "../settings/api";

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
}: {
  profiles: ProviderProfile[];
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
}) {
  const [search, setSearch] = useState("");
  const pick = (next: string) =>
    onSelect({ profileId: activeProfile.id, model: next });
  const typed = search.trim();
  const offerTyped =
    takesTypedModels(activeProfile) &&
    !!typed &&
    !models.some((option) => option.id === typed);
  return (
    <Command
      className="model-picker rounded-none! bg-transparent p-0"
      defaultValue={model === null ? undefined : `model ${model}`}
    >
      <CommandInput
        placeholder={
          takesTypedModels(activeProfile)
            ? "Search or type a model ID…"
            : "Search models…"
        }
        value={search}
        onValueChange={setSearch}
      />
      <CommandList>
        <CommandEmpty>No matching model.</CommandEmpty>
        {profiles.length > 1 && (
          <>
            <CommandGroup heading="Profile">
              {profiles.map((profile) => (
                <CommandItem
                  key={profile.id}
                  value={`profile ${profile.id}`}
                  keywords={[profile.name]}
                  data-checked={profile.id === activeProfile.id}
                  disabled={disabled}
                  onSelect={() => onBrowse(profile.id)}
                >
                  <span className="truncate">{profile.name}</span>
                </CommandItem>
              ))}
            </CommandGroup>
            <CommandSeparator />
          </>
        )}
        <CommandGroup
          heading={profiles.length > 1 ? "Model" : activeProfile.name}
        >
          {offerTyped && (
            <CommandItem
              value={`typed ${typed}`}
              keywords={[typed]}
              disabled={disabled}
              onSelect={() => pick(typed)}
            >
              <span className="truncate">Use “{typed}”</span>
            </CommandItem>
          )}
          {models.map((option) => (
            <CommandItem
              key={option.id}
              value={`model ${option.id}`}
              keywords={[option.name || option.id]}
              data-checked={option.id === model}
              disabled={disabled}
              onSelect={() => pick(option.id)}
            >
              <span className="truncate" title={option.id}>
                {option.name || option.id}
              </span>
              {option.is_free && <span className="model-picker-tag">Free</span>}
            </CommandItem>
          ))}
          {loading && (
            <div role="status" className="model-picker-status">
              <Spinner /> Loading models…
            </div>
          )}
          {!!error && (
            <div className="model-picker-status">
              <ErrorNotice error={error} />
            </div>
          )}
          {!!error && onRetry && (
            <CommandItem value="retry loading models" onSelect={onRetry}>
              <QuietIcon name="refresh" />
              Retry loading models
            </CommandItem>
          )}
        </CommandGroup>
        <CommandSeparator />
        <CommandGroup>
          <CommandItem
            value="manage providers"
            className="model-picker-manage"
            onSelect={onManage}
          >
            <QuietIcon name="settings" />
            Manage providers…
          </CommandItem>
        </CommandGroup>
      </CommandList>
    </Command>
  );
}
