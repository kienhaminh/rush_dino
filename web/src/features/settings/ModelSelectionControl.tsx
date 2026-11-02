import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { Config, ModelSelection } from "./api";

/** Auto lets Jev pick each message's model and needs a TypeSafe key; manual uses Main's picker. */
export function ModelSelectionControl({ config }: { config: Config }) {
  const client = useQueryClient();
  const [key, setKey] = useState("");
  const keySet = !!config.agent?.typesafe_key_set;
  const selection = config.agent?.effective_model_selection ?? "manual";
  const selections = [
    { value: "manual", label: "Manual" },
    { value: "auto", label: "Auto (Jev)", disabled: !keySet },
  ];
  const saveSelection = useMutation({
    mutationFn: (next: ModelSelection) => settingsApi.saveModelSelection(next),
    onSuccess: (updated) => client.setQueryData(settingsKeys.config, updated),
  });
  const saveKey = useMutation({
    mutationFn: async (value: string) => {
      await settingsApi.saveTypeSafeKey(value);
      return settingsApi.saveModelSelection("auto");
    },
    onSuccess: (updated) => {
      setKey("");
      client.setQueryData(settingsKeys.config, updated);
    },
  });
  return (
    <div className="flex flex-col gap-0">
      <div>
        <FieldGroup spacing="none" variant="divided">
          <Field density="compact-row" orientation="responsive">
            <FieldContent className="min-w-0">
              <FieldLabel htmlFor="settings-model-selection">
                Model selection
              </FieldLabel>
              <FieldDescription size="sm">
                {selection === "auto"
                  ? "Jev picks the model and effort of each message."
                  : "Runs use the model picked in Main chat."}
              </FieldDescription>
            </FieldContent>
            <Select
              items={selections}
              value={selection}
              disabled={saveSelection.isPending}
              onValueChange={(value) => {
                if (value === "manual" || value === "auto") {
                  saveSelection.mutate(value as ModelSelection);
                }
              }}
            >
              <SelectTrigger
                className="w-36 shrink-0"
                size="sm"
                id="settings-model-selection"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup>
                  {selections.map(({ value, label, disabled }) => (
                    <SelectItem key={value} value={value} disabled={disabled}>
                      {label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </Field>
          {!keySet && (
            <Field density="compact-row" orientation="responsive">
              <FieldContent className="min-w-0">
                <FieldLabel htmlFor="settings-typesafe-key">
                  TypeSafe API key
                </FieldLabel>
                <FieldDescription size="sm">
                  Needed for Auto. Stored in credentials.toml on the local
                  server.
                </FieldDescription>
              </FieldContent>
              <form
                className="flex flex-wrap items-center gap-2"
                onSubmit={(event) => {
                  event.preventDefault();
                  if (key.trim()) saveKey.mutate(key.trim());
                }}
              >
                <Input
                  className="w-48 min-w-0 flex-1"
                  id="settings-typesafe-key"
                  type="password"
                  autoComplete="off"
                  value={key}
                  onChange={(event) => setKey(event.target.value)}
                />
                <Button
                  size="sm"
                  type="submit"
                  disabled={!key.trim() || saveKey.isPending}
                >
                  {saveKey.isPending ? "Saving…" : "Use Auto"}
                </Button>
              </form>
            </Field>
          )}
        </FieldGroup>
      </div>
      <ErrorNotice error={saveSelection.error ?? saveKey.error} />
    </div>
  );
}
