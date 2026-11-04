import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "./api";
import type { Config } from "./api";

export function TypeSafeCredential({ config }: { config: Config }) {
  const client = useQueryClient();
  const [key, setKey] = useState("");
  const saveKey = useMutation({
    mutationFn: settingsApi.saveTypeSafeKey,
    onSuccess: async () => {
      setKey("");
      await client.invalidateQueries({ queryKey: settingsKeys.config });
    },
  });
  return (
    <>
      <Field density="compact-row" orientation="responsive">
        <FieldContent className="min-w-0">
          <FieldLabel htmlFor="settings-typesafe-key">
            TypeSafe API key
          </FieldLabel>
          <FieldDescription size="sm">
            {config.agent?.typesafe_key_set
              ? "Connected."
              : "Stored in credentials.toml on the local server."}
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
            {saveKey.isPending ? "Saving…" : "Save"}
          </Button>
        </form>
      </Field>
      <ErrorNotice error={saveKey.error} />
    </>
  );
}
