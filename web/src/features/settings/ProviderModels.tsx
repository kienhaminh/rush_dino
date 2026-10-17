import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { X } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";
import { useProviderModelChoice } from "./useProviderModelChoice";

export function ProviderModels({
  profile,
  onClose,
}: {
  profile: ProviderProfile;
  onClose: () => void;
}) {
  const [search, setSearch] = useState("");
  const { selection, selectedModel, followsDefault } =
    useProviderModelChoice(profile);
  const models = useQuery({
    queryKey: settingsKeys.models(profile.id),
    queryFn: ({ signal }) => settingsApi.models(profile.id, signal),
  });
  const query = search.trim().toLowerCase();
  const filtered = models.data?.filter((model) =>
    `${model.id} ${model.name ?? ""}`.toLowerCase().includes(query),
  );
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent
        showCloseButton={false}
        className="flex h-[min(560px,calc(100dvh-2rem))] flex-col gap-3 overflow-hidden sm:max-w-[480px]"
      >
        <DialogHeader className="shrink-0 gap-1">
          <div className="flex items-center justify-between gap-3">
            <DialogTitle
              className="min-w-0 truncate text-sm"
              title={profile.name}
            >
              Models · {profile.name}
            </DialogTitle>
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label="Close dialog"
              onClick={onClose}
            >
              <X />
            </Button>
          </div>
          <div className="flex min-w-0 items-center justify-between gap-3">
            <DialogDescription
              className="min-w-0 truncate text-xs"
              title={profile.default_model}
            >
              Default model: {profile.default_model}
            </DialogDescription>
            {profile.provider_kind === "openrouter" ? (
              <Button
                size="sm"
                variant="ghost"
                disabled={selection.isPending || followsDefault}
                onClick={() => selection.mutate(null)}
              >
                {followsDefault ? "Selected" : "Use default"}
              </Button>
            ) : null}
          </div>
        </DialogHeader>
        <Input
          className="shrink-0"
          aria-label="Search models"
          placeholder="Search models…"
          value={search}
          onChange={(event) => setSearch(event.target.value)}
        />
        <p className="shrink-0 text-xs text-muted-foreground" role="status">
          {filtered?.length ?? 0} of {models.data?.length ?? 0} models
        </p>
        <ErrorNotice error={selection.error} />
        <ScrollArea
          className="min-h-0 flex-1"
          viewportProps={{
            "aria-label": `Models · ${profile.name} content`,
            tabIndex: 0,
          }}
        >
          <div className="pr-3">
            <AsyncContent
              pending={models.isPending}
              error={models.error}
              retry={() => models.refetch()}
            >
              {filtered?.length ? (
                <ul aria-label="Models" className="divide-y divide-border">
                  {filtered.map((model) => (
                    <li
                      key={model.id}
                      className="flex min-w-0 items-start justify-between gap-3 py-2"
                    >
                      <div className="min-w-0 break-words">
                        <p className="text-sm">{model.name || model.id}</p>
                        {model.name && model.name !== model.id ? (
                          <p className="mt-0.5 text-xs text-muted-foreground">
                            {model.id}
                          </p>
                        ) : null}
                      </div>
                      <div className="flex shrink-0 flex-col items-end gap-1">
                        {model.id === profile.default_model ? (
                          <Badge variant="secondary">Default</Badge>
                        ) : null}
                        {model.openrouter?.is_free ? (
                          <Badge variant="outline">Free</Badge>
                        ) : null}
                        {profile.provider_kind === "openrouter" ? (
                          <Button
                            size="sm"
                            variant="ghost"
                            disabled={
                              selection.isPending || selectedModel === model.id
                            }
                            onClick={() => selection.mutate(model.id)}
                          >
                            {selectedModel === model.id
                              ? "Selected"
                              : selection.isPending &&
                                  selection.variables === model.id
                                ? "Saving…"
                                : "Use model"}
                          </Button>
                        ) : null}
                      </div>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="py-4 text-sm text-muted-foreground">
                  {query
                    ? "No models match your search."
                    : "No models in this catalog."}
                </p>
              )}
            </AsyncContent>
          </div>
        </ScrollArea>
        <div
          className="flex shrink-0 items-center justify-between gap-4 border-t pt-3"
          data-slot="modal-footer"
        >
          <p className="text-xs text-muted-foreground">
            Use Test connection to verify access.
          </p>
          <Button variant="outline" onClick={onClose}>
            Close
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
