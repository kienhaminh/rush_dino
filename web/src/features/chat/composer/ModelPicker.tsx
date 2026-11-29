import { useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Check, ChevronDown, Sparkles } from "lucide-react";
import { Button } from "@/components/ui/button";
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
  PopoverHeader,
  PopoverTitle,
  PopoverDescription,
} from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";
import { Tabs, TabsList, TabsTrigger, TabsContent } from "@/components/ui/tabs";
import { ProviderLogo } from "@/components/ProviderLogo";
import { ErrorNotice } from "@/components/AsyncContent";
import { modelDisplayName } from "./modelName";
import {
  settingsApi,
  settingsKeys,
  type AvailableModel,
  type ProviderProfile,
} from "../../settings/api";

export type ChatModelChoice = { profileId: string; model: string } | null;

export function ModelPicker({
  profiles,
  choice,
  onChange,
  disabled,
  autoLabel = "Auto",
  autoDescription,
  side = "top",
}: {
  profiles: ProviderProfile[];
  choice: ChatModelChoice;
  onChange: (choice: ChatModelChoice) => void;
  disabled: boolean;
  autoLabel?: string;
  autoDescription?: string;
  side?: "top" | "bottom" | "left" | "right";
}) {
  const [open, setOpen] = useState(false);
  const [browsing, setBrowsing] = useState("");
  const [search, setSearch] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);
  const client = useQueryClient();
  const chosenLabel = choice
    ? modelDisplayName(
        choice.model,
        client
          .getQueryData<AvailableModel[]>(settingsKeys.models(choice.profileId))
          ?.find?.((m) => m.id === choice.model)?.name,
      )
    : autoLabel;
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
          <Button
            type="button"
            size="sm"
            variant="ghost"
            disabled={disabled}
            aria-label="Choose model"
            title={
              choice
                ? `${chosenLabel} (${choice.model}) · ${profiles.find((p) => p.id === choice.profileId)?.name ?? "Provider unavailable"}`
                : `${autoLabel} · Bot default model`
            }
            className="max-w-44 min-w-0 justify-between"
          />
        }
      >
        <span className="truncate">{chosenLabel}</span>
        <ChevronDown data-icon="inline-end" />
      </PopoverTrigger>
      <PopoverContent
        side={side}
        align="end"
        collisionPadding={16}
        initialFocus={searchRef}
        className="w-[26rem] max-w-[calc(100vw-2rem)]"
      >
        <PopoverHeader>
          <PopoverTitle>Choose model</PopoverTitle>
          <PopoverDescription>
            {autoDescription ??
              "Applies to the next turn. Auto uses the harness default model and connection."}
          </PopoverDescription>
        </PopoverHeader>
        <Tabs
          orientation="vertical"
          value={profile?.id ?? ""}
          onValueChange={(value) => {
            if (typeof value === "string" && value) {
              setBrowsing(value);
              setSearch("");
            }
          }}
          className="min-h-0 items-start"
        >
          <div className="flex shrink-0 flex-col items-center gap-1">
            <Button
              type="button"
              variant="ghost"
              size="icon-lg"
              aria-label={autoLabel}
              title={autoLabel}
              aria-pressed={!choice}
              className="relative"
              onClick={() => pick(null)}
            >
              <Sparkles aria-hidden="true" />
              {!choice && <CurrentMark />}
            </Button>
            {profiles.length > 0 && <Separator />}
            {profiles.length > 0 && (
              <TabsList aria-label="Model providers">
                {profiles.map((p) => (
                  <TabsTrigger
                    key={p.id}
                    value={p.id}
                    aria-label={p.name}
                    title={p.name}
                    iconOnly
                  >
                    <span className="flex size-4 shrink-0 items-center justify-center">
                      <ProviderLogo kind={p.provider_kind} />
                    </span>
                    {choice?.profileId === p.id && <CurrentMark />}
                  </TabsTrigger>
                ))}
              </TabsList>
            )}
          </div>
          {profile && (
            <TabsContent value={profile.id} className="min-h-80 min-w-0">
              <p className="truncate pb-1 text-xs font-medium text-muted-foreground">
                {profile.name}
              </p>
              <Command variant="embedded">
                <CommandInput
                  ref={searchRef}
                  aria-label="Search models"
                  placeholder={
                    canType ? "Search or type an ID…" : "Search models…"
                  }
                  value={search}
                  onValueChange={setSearch}
                />
                <CommandList scrollArea aria-label={`${profile.name} models`}>
                  <CommandGroup>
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
                        keywords={[modelDisplayName(model.id, model.name)]}
                        data-checked={
                          choice?.profileId === profile.id &&
                          choice?.model === model.id
                        }
                        onSelect={() =>
                          pick({ profileId: profile.id, model: model.id })
                        }
                      >
                        <span className="min-w-0 truncate" title={model.id}>
                          {modelDisplayName(model.id, model.name)}
                        </span>
                      </CommandItem>
                    ))}
                  </CommandGroup>
                  {!models.isFetching && !models.isError && (
                    <CommandEmpty>
                      {typed ? "No matching model." : "No models listed."}
                    </CommandEmpty>
                  )}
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
            </TabsContent>
          )}
        </Tabs>
        <Separator />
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

function CurrentMark() {
  return (
    <Check
      aria-label="Current choice"
      className="absolute -top-0.5 -right-0.5 size-3"
    />
  );
}
