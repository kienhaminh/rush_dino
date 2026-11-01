import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Modal } from "@/components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "../settings/api";
import { experimentKeys, experimentsApi } from "./api";
import type { ExperimentModel, ExperimentView } from "./api";
import { sameModel } from "./experiment-model";

type Option = { value: string; label: string };

function OptionSelect({
  label,
  options,
  value,
  placeholder,
  disabled,
  onChange,
}: {
  label: string;
  options: Option[];
  value: string;
  placeholder: string;
  disabled?: boolean;
  onChange: (value: string) => void;
}) {
  return (
    <Select
      items={options}
      value={value || null}
      onValueChange={(next) => {
        if (typeof next === "string") onChange(next);
      }}
      disabled={disabled}
    >
      <SelectTrigger className="w-full max-w-full" aria-label={label}>
        <SelectValue placeholder={placeholder} />
      </SelectTrigger>
      <SelectContent align="start" alignItemWithTrigger={false}>
        <SelectGroup>
          {options.map((option) => (
            <SelectItem key={option.value} value={option.value}>
              {option.label}
            </SelectItem>
          ))}
        </SelectGroup>
      </SelectContent>
    </Select>
  );
}

/** A provider profile, then one of the models its catalog lists. */
function ModelPicker({
  value,
  disabled,
  onChange,
}: {
  value: ExperimentModel;
  disabled?: boolean;
  onChange: (model: ExperimentModel) => void;
}) {
  const profiles = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
  });
  const models = useQuery({
    queryKey: settingsKeys.models(value.profileId),
    queryFn: ({ signal }) => settingsApi.models(value.profileId, signal),
    enabled: Boolean(value.profileId),
  });
  const modelOptions = (models.data ?? []).map((model) => ({
    value: model.id,
    label: model.name || model.id,
  }));
  return (
    <div className="grid gap-3 sm:grid-cols-2">
      <label className="block space-y-1 text-sm font-medium">
        Provider
        <OptionSelect
          label="Provider"
          placeholder={profiles.isPending ? "Loading…" : "Select a provider"}
          options={(profiles.data ?? []).map((profile) => ({
            value: profile.id,
            label: profile.name,
          }))}
          value={value.profileId}
          disabled={disabled}
          onChange={(profileId) => onChange({ profileId, model: "" })}
        />
      </label>
      <label className="block space-y-1 text-sm font-medium">
        Model
        {value.profileId && models.isSuccess && modelOptions.length === 0 ? (
          <Input
            aria-label="Model"
            placeholder="Model ID"
            value={value.model}
            disabled={disabled}
            onChange={(event) =>
              onChange({ ...value, model: event.target.value })
            }
          />
        ) : (
          <OptionSelect
            label="Model"
            placeholder={
              !value.profileId
                ? "Select a provider first"
                : models.isPending
                  ? "Loading…"
                  : "Select a model"
            }
            options={modelOptions}
            value={value.model}
            disabled={disabled || !value.profileId}
            onChange={(model) => onChange({ ...value, model })}
          />
        )}
      </label>
      {profiles.isError || models.isError ? (
        <div className="sm:col-span-2">
          <ErrorNotice error={profiles.error ?? models.error} />
        </div>
      ) : null}
    </div>
  );
}

const emptyModel: ExperimentModel = { profileId: "", model: "" };
const isChosen = (model: ExperimentModel) =>
  Boolean(model.profileId && model.model.trim());

function DialogFooter({
  busy,
  canSubmit,
  submitLabel,
  onClose,
  onSubmit,
}: {
  busy: boolean;
  canSubmit: boolean;
  submitLabel: string;
  onClose: () => void;
  onSubmit: () => void;
}) {
  return (
    <div className="flex justify-end gap-2">
      <Button variant="outline" disabled={busy} onClick={onClose}>
        Cancel
      </Button>
      <Button disabled={busy || !canSubmit} onClick={onSubmit}>
        {submitLabel}
      </Button>
    </div>
  );
}

export function CreateExperimentDialog({ onClose }: { onClose: () => void }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [model, setModel] = useState(emptyModel);
  const create = useMutation({
    mutationFn: () =>
      experimentsApi.create({
        name: name.trim(),
        description: description.trim(),
        models: [{ ...model, model: model.model.trim() }],
      }),
    onSuccess: async (created) => {
      await client.invalidateQueries({ queryKey: experimentKeys.all });
      onClose();
      navigate(`/experiments/${encodeURIComponent(created.id)}`);
    },
  });
  return (
    <Modal
      title="New experiment"
      busy={create.isPending}
      onClose={onClose}
      footer={
        <DialogFooter
          busy={create.isPending}
          canSubmit={Boolean(name.trim()) && isChosen(model)}
          submitLabel={create.isPending ? "Creating…" : "Create experiment"}
          onClose={onClose}
          onSubmit={() => create.mutate()}
        />
      }
    >
      <div className="space-y-4 p-1">
        <p className="text-sm text-muted-foreground">
          Run the same inputs with several models through the current harness.
          Start with one model; add more from the experiment.
        </p>
        <label className="block space-y-1 text-sm font-medium">
          Name
          <Input
            aria-label="Experiment name"
            value={name}
            disabled={create.isPending}
            onChange={(event) => setName(event.target.value)}
          />
        </label>
        <label className="block space-y-1 text-sm font-medium">
          Description{" "}
          <span className="font-normal text-muted-foreground">(optional)</span>
          <Textarea
            aria-label="Experiment description"
            rows={3}
            value={description}
            disabled={create.isPending}
            onChange={(event) => setDescription(event.target.value)}
          />
        </label>
        <ModelPicker
          value={model}
          disabled={create.isPending}
          onChange={setModel}
        />
        <ErrorNotice error={create.error} />
      </div>
    </Modal>
  );
}

export function AddModelDialog({
  experiment,
  onClose,
}: {
  experiment: ExperimentView;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const [model, setModel] = useState(emptyModel);
  const listed = experiment.models.some((m) =>
    sameModel(m, { ...model, model: model.model.trim() }),
  );
  const add = useMutation({
    mutationFn: () =>
      experimentsApi.setModels(experiment.id, [
        ...experiment.models,
        { ...model, model: model.model.trim() },
      ]),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: experimentKeys.all });
      onClose();
    },
  });
  return (
    <Modal
      title="Add model"
      busy={add.isPending}
      onClose={onClose}
      footer={
        <DialogFooter
          busy={add.isPending}
          canSubmit={isChosen(model) && !listed}
          submitLabel={add.isPending ? "Adding…" : "Add model"}
          onClose={onClose}
          onSubmit={() => add.mutate()}
        />
      }
    >
      <div className="space-y-4 p-1">
        <p className="text-sm text-muted-foreground">
          Trials run from now on include this model. Finished Trials keep the
          model they ran.
        </p>
        <ModelPicker
          value={model}
          disabled={add.isPending}
          onChange={setModel}
        />
        {listed ? (
          <p className="text-sm text-muted-foreground">
            This experiment already compares that model.
          </p>
        ) : null}
        <ErrorNotice error={add.error} />
      </div>
    </Modal>
  );
}

export function ArchiveExperimentDialog({
  experiment,
  onClose,
}: {
  experiment: ExperimentView;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const archive = useMutation({
    mutationFn: () => experimentsApi.archive(experiment.id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: experimentKeys.all });
      onClose();
    },
  });
  return (
    <Modal
      title={`Archive ${experiment.name}?`}
      busy={archive.isPending}
      onClose={onClose}
      footer={
        <div className="flex justify-end gap-2">
          <Button
            variant="outline"
            disabled={archive.isPending}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button
            variant="destructive"
            disabled={archive.isPending}
            onClick={() => archive.mutate()}
          >
            {archive.isPending ? "Archiving…" : "Archive"}
          </Button>
        </div>
      }
    >
      <div className="space-y-3 p-1 text-sm text-muted-foreground">
        <p>
          Archiving stops its running and queued Trials and deletes every
          Trial's files, including the changes they made. Recorded results stay
          readable; the experiment can no longer run.
        </p>
        <ErrorNotice error={archive.error} />
      </div>
    </Modal>
  );
}
