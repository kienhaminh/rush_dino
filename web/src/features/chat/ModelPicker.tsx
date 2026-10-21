import { QuietIcon } from "@/components/QuietIcon";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
} from "@/components/ui/command";
import { Spinner } from "@/components/ui/spinner";
import { ErrorNotice } from "../../components/AsyncContent";
import type { AvailableModel, ProviderProfile } from "../settings/api";

export type ChatModelChoice = { profileId: string; model: string | null };

/** The composer's model menu: profiles, then the active profile's models. */
export function ModelPicker({
  profiles,
  activeProfile,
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
  activeProfile: ProviderProfile;
  models: AvailableModel[];
  /** The picked model, or null while the profile default is used. */
  model: string | null;
  loading: boolean;
  error?: unknown;
  onRetry?: () => void;
  disabled: boolean;
  onSelect: (choice: ChatModelChoice) => void;
  onManage: () => void;
}) {
  const pick = (profileId: string, next: string | null) =>
    onSelect({ profileId, model: next });
  return (
    <Command
      className="model-picker rounded-none! bg-transparent p-0"
      defaultValue={model === null ? "profile default" : `model ${model}`}
    >
      <CommandInput placeholder="Search models…" />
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
                  onSelect={() => {
                    if (profile.id !== activeProfile.id) pick(profile.id, null);
                  }}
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
          <CommandItem
            value="profile default"
            keywords={[activeProfile.default_model]}
            data-checked={model === null}
            disabled={disabled || !activeProfile.default_model}
            onSelect={() => pick(activeProfile.id, null)}
          >
            <span>Profile default</span>
            <span className="model-picker-hint truncate">
              {activeProfile.default_model || "not set"}
            </span>
          </CommandItem>
          {models.map((option) => (
            <CommandItem
              key={option.id}
              value={`model ${option.id}`}
              keywords={[option.name || option.id]}
              data-checked={model !== null && option.id === model}
              disabled={disabled}
              onSelect={() => pick(activeProfile.id, option.id)}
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
