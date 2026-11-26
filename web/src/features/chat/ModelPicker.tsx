import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { ChevronDown } from "lucide-react";
import { Button } from "@/components/ui/button";
import { InputGroupButton } from "@/components/ui/input-group";
import {
  Command,
  CommandInput,
  CommandList,
  CommandGroup,
  CommandItem,
  CommandEmpty,
} from "@/components/ui/command";
import {
  Popover,
  PopoverTrigger,
  PopoverContent,
  PopoverTitle,
  PopoverDescription,
} from "@/components/ui/popover";
import {
  Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectGroup,
  SelectItem,
} from "@/components/ui/select";
import { ErrorNotice } from "../../components/AsyncContent";
import {
  settingsApi,
  settingsKeys,
  type ProviderProfile,
} from "../settings/api";

export type ChatModelChoice = { profileId: string; model: string } | null;

export function ModelPicker({
  profiles,
  choice,
  onChange,
  disabled,
  triggerVariant = "composer",
  autoLabel = "Auto",
  autoDescription,
  side = "top",
}: {
  profiles: ProviderProfile[];
  choice: ChatModelChoice;
  onChange: (choice: ChatModelChoice) => void;
  disabled: boolean;
  triggerVariant?: "composer" | "panel";
  autoLabel?: string;
  autoDescription?: string;
  side?: "top" | "bottom" | "left" | "right";
}) {
  const [open, setOpen] = useState(false);
  const [browsing, setBrowsing] = useState("");
  const [search, setSearch] = useState("");
  const profile =
    profiles.find((p) => p.id === browsing) ??
    profiles.find((p) => p.id === choice?.profileId) ??
    profiles[0];
  const models = useQuery({
    queryKey: settingsKeys.models(profile?.id ?? ""),
    queryFn: ({ signal }) => settingsApi.models(profile!.id, signal),
    enabled: open && !!profile,
  });
  const modelList = Array.isArray(models.data) ? models.data : [];
  const pick = (next: ChatModelChoice) => {
    onChange(next);
    setOpen(false);
    setSearch("");
  };
  const typed = search.trim();
  const canType =
    profile &&
    ["openai", "anthropic"].includes(profile.provider_kind) &&
    !!profile.base_url;
  return (
    <Popover open={open && !disabled} onOpenChange={setOpen}>
      <PopoverTrigger
        render={
          triggerVariant === "panel" ? (
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={disabled}
              aria-label="Choose model"
              title={
                choice
                  ? `${choice.model} · ${profiles.find((p) => p.id === choice.profileId)?.name ?? "Provider unavailable"}`
                  : `${autoLabel} · Bot default model`
              }
              className="w-full justify-between"
            />
          ) : (
            <InputGroupButton
              size="sm"
              variant="outline"
              disabled={disabled}
              aria-label="Choose model"
              title={
                choice
                  ? `${choice.model} · ${profiles.find((p) => p.id === choice.profileId)?.name ?? "Provider unavailable"}`
                  : `${autoLabel} · Main’s default model`
              }
              className="min-w-0 max-w-32 sm:max-w-44"
            />
          )
        }
      >
        <span className="truncate">{choice?.model ?? autoLabel}</span>
        <ChevronDown data-icon="inline-end" />
      </PopoverTrigger>
      <PopoverContent
        side={side}
        align="end"
        collisionPadding={16}
        className="w-80 max-w-[calc(100vw-2rem)]"
      >
        <PopoverTitle>Choose model</PopoverTitle>
        <PopoverDescription>
          {autoDescription ??
            "Applies to the next turn. Auto uses the harness default model and connection."}
        </PopoverDescription>
        {profile && (
          <Select
            items={profiles.map((p) => ({ value: p.id, label: p.name }))}
            value={profile.id}
            onValueChange={(value) => {
              if (value) {
                setBrowsing(value);
                setSearch("");
              }
            }}
          >
            <SelectTrigger aria-label="Model provider" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="start" alignItemWithTrigger={false}>
              <SelectGroup>
                {profiles.map((p) => (
                  <SelectItem key={p.id} value={p.id}>
                    {p.name}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
        )}
        <Command variant="embedded">
          <CommandInput
            aria-label="Search models"
            placeholder={
              canType ? "Search or type a model ID…" : "Search models…"
            }
            value={search}
            onValueChange={setSearch}
          />
          <CommandList scrollArea aria-label="Chat models">
            <CommandGroup forceMount>
              <CommandItem
                value="Auto"
                forceMount
                data-checked={!choice}
                onSelect={() => pick(null)}
              >
                Auto
              </CommandItem>
            </CommandGroup>
            <CommandGroup heading={profile?.name ?? "Models"}>
              {canType &&
                typed &&
                !modelList.some((m) => m.id === typed) && (
                  <CommandItem
                    value={`Use ${typed}`}
                    onSelect={() =>
                      pick({ profileId: profile.id, model: typed })
                    }
                  >
                    Use “{typed}”
                  </CommandItem>
                )}
              {modelList.map((model) => (
                <CommandItem
                  key={model.id}
                  value={model.id}
                  keywords={[model.name ?? ""]}
                  data-checked={
                    choice?.profileId === profile?.id &&
                    choice?.model === model.id
                  }
                  onSelect={() =>
                    pick({ profileId: profile!.id, model: model.id })
                  }
                >
                  <span className="min-w-0 truncate" title={model.id}>
                    {model.name || model.id}
                  </span>
                </CommandItem>
              ))}
            </CommandGroup>
            <CommandEmpty>No matching model.</CommandEmpty>
          </CommandList>
        </Command>
        {models.isFetching && <p role="status">Loading models…</p>}
        <ErrorNotice error={models.error} />
        {models.isError && (
          <Button
            variant="outline"
            size="sm"
            onClick={() => void models.refetch()}
          >
            Retry models
          </Button>
        )}
        <Link
          to="/settings?section=providers"
          className="text-xs underline text-muted-foreground hover:text-foreground"
        >
          Manage providers
        </Link>
      </PopoverContent>
    </Popover>
  );
}
