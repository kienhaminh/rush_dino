import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { X } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { AsyncContent } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";

export function ProviderModels({
  profile,
  onClose,
}: {
  profile: ProviderProfile;
  onClose: () => void;
}) {
  const [search, setSearch] = useState("");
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
        className="flex h-[min(560px,calc(100dvh-2rem))] flex-col overflow-hidden sm:max-w-[480px]"
      >
        <div className="flex min-h-0 flex-1 flex-col gap-3">
          <DialogHeader className="shrink-0">
            <div className="flex items-center justify-between gap-3">
              <DialogTitle className="min-w-0" title={profile.name}>
                <span className="block truncate text-sm">
                  Models · {profile.name}
                </span>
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
                  <ul aria-label="Models" className="divide-y divide-hair">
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
                          {model.openrouter?.is_free ? (
                            <Badge variant="positive">Free</Badge>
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
        </div>
        <div
          className="flex shrink-0 items-center justify-between gap-4 border-t border-hair pt-3"
          data-slot="modal-footer"
        >
          <p className="text-xs text-muted-foreground">
            Use Test connection to verify access.
          </p>
          <Button size="lg" variant="outline" onClick={onClose}>
            Close
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
