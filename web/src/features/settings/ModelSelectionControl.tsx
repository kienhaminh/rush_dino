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
  NativeSelect,
  NativeSelectOption,
} from "@/components/ui/native-select";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { Config, ModelSelection } from "./api";

/** Auto lets Jev pick each message's model and needs a TypeSafe key; manual uses Main's picker. */
export function ModelSelectionControl({ config }: { config: Config }) {
  const client = useQueryClient();
  const [key, setKey] = useState("");
  const keySet = !!config.agent?.typesafe_key_set;
  const selection = config.agent?.effective_model_selection ?? "manual";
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
      <FieldGroup className="gap-0 divide-y divide-border px-4">
        <Field className="min-h-14 py-2.5" orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="settings-model-selection">
              Model selection
            </FieldLabel>
            <FieldDescription className="text-xs">
              {selection === "auto"
                ? "Jev picks the model and effort of each message."
                : "Runs use the model picked in Main chat."}
            </FieldDescription>
          </FieldContent>
          <NativeSelect
            className="w-36"
            id="settings-model-selection"
            value={selection}
            disabled={saveSelection.isPending}
            onChange={(event) =>
              saveSelection.mutate(event.target.value as ModelSelection)
            }
          >
            <NativeSelectOption value="manual">Manual</NativeSelectOption>
            <NativeSelectOption value="auto" disabled={!keySet}>
              Auto (Jev)
            </NativeSelectOption>
          </NativeSelect>
        </Field>
        {!keySet && (
          <Field className="min-h-14 py-2.5" orientation="horizontal">
            <FieldContent>
              <FieldLabel htmlFor="settings-typesafe-key">
                TypeSafe API key
              </FieldLabel>
              <FieldDescription className="text-xs">
                Needed for Auto. Stored in credentials.toml on the local server.
              </FieldDescription>
            </FieldContent>
            <form
              className="flex items-center gap-2"
              onSubmit={(event) => {
                event.preventDefault();
                if (key.trim()) saveKey.mutate(key.trim());
              }}
            >
              <Input
                className="w-48"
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
      <ErrorNotice error={saveSelection.error ?? saveKey.error} />
    </div>
  );
}
