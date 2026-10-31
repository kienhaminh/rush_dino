import { useRef, useState, type ReactNode } from "react";
import { useQuery, type UseQueryResult } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { AvailableModel, ProviderProfile } from "./api";
import { useProviderModelChoice } from "./useProviderModelChoice";

/**
 * A provider's free-model count beside its name, opening the list of those
 * models to pick one for chat.
 */
export function FreeModels({
  profile,
  models,
  free,
  tags,
  error,
}: {
  profile: ProviderProfile;
  models: UseQueryResult<AvailableModel[]>;
  free: AvailableModel[];
  /** The tags under each model's name; just "Free" when not given. */
  tags?: (model: AvailableModel) => ReactNode;
  /** An error from the caller, such as a failed catalog sync. */
  error?: Error | null;
}) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const { selection, selectedModel } = useProviderModelChoice(profile);
  const navigate = useNavigate();
  const label = `${free.length} free ${free.length === 1 ? "model" : "models"}`;
  return (
    <>
      <Badge
        variant={free.length ? "positive" : "secondary"}
        className="cursor-pointer"
        render={
          <button
            ref={trigger}
            type="button"
            aria-haspopup="dialog"
            aria-label={`Free models for ${profile.name}`}
            disabled={models.isPending && !models.data}
            onClick={() => setOpen(true)}
          />
        }
      >
        {models.isPending
          ? "Loading…"
          : models.isError && !models.data
            ? "Unavailable"
            : label}
      </Badge>
      {open && (
        <Modal
          title="Free models"
          onClose={() => setOpen(false)}
          finalFocus={trigger}
        >
          <ErrorNotice error={error ?? models.error ?? selection.error} />
          <div className="pb-3">
            <p
              className="text-xs break-words text-muted-foreground"
              role="status"
            >
              {models.isPending
                ? "Loading models…"
                : models.data
                  ? `Total: ${label}`
                  : "Models unavailable"}
              {selectedModel ? ` · Chat: ${selectedModel}` : ""}
            </p>
          </div>
          <div
            className="settings-free-models"
            role="region"
            aria-label={`Free models · ${profile.name}`}
          >
            {free.map((model) => (
              <div key={model.id} className="settings-row">
                <div className="settings-row-content">
                  <p className="settings-row-name">{model.name || model.id}</p>
                  <div className="settings-free-model-tags">
                    {tags ? (
                      tags(model)
                    ) : (
                      <Badge variant="positive">Free</Badge>
                    )}
                  </div>
                  <p className="settings-row-description settings-free-model-id">
                    {model.id}
                  </p>
                </div>
                <Button
                  variant="soft"
                  disabled={selection.isPending || selectedModel === model.id}
                  // Back to chat once saved, where the composer shows the model.
                  onClick={() =>
                    selection.mutate(model.id, {
                      onSuccess: () => navigate("/chat"),
                    })
                  }
                >
                  {selectedModel === model.id ? "Selected" : "Use model"}
                </Button>
              </div>
            ))}
          </div>
        </Modal>
      )}
    </>
  );
}

const DAY = 24 * 60 * 60;

/**
 * "New" with how long ago, for a model that turned up within the last week;
 * nothing for an older one or an unknown date. Times are Unix seconds.
 */
export function NewTag({
  since,
  now,
}: {
  since: number | null | undefined;
  now: number;
}) {
  if (!since) return null;
  const days = Math.floor((now - since) / DAY);
  if (days < 0 || days >= 7) return null;
  return (
    <Badge title={new Date(since * 1000).toLocaleDateString()}>
      New · {days === 0 ? "today" : `${days}d ago`}
    </Badge>
  );
}

/** Every model the Vercel AI Gateway catalog prices at nothing per token. */
export function VercelFreeModels({ profile }: { profile: ProviderProfile }) {
  const models = useQuery({
    queryKey: settingsKeys.models(profile.id),
    queryFn: ({ signal }) => settingsApi.models(profile.id, signal),
    refetchInterval: 60_000,
  });
  const now = models.dataUpdatedAt / 1000;
  // Newest release first, so the models tagged New lead the list.
  const free =
    models.data
      ?.filter((model) => model.is_free)
      .sort((a, b) => (b.released_at ?? 0) - (a.released_at ?? 0)) ?? [];
  return (
    <FreeModels
      profile={profile}
      models={models}
      free={free}
      tags={(model) => (
        <>
          <NewTag since={model.released_at} now={now} />
          <Badge variant="positive">Free</Badge>
        </>
      )}
    />
  );
}
