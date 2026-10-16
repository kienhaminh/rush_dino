import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { Badge } from "@/components/ui/badge";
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
import type { Config } from "./api";

export function SettingsForm({ config }: { config: Config }) {
  const client = useQueryClient();
  const editRevisionRef = useRef(0);
  const submissionRef = useRef(0);
  const [editRevision, setEditRevision] = useState(0);
  const [savedRevision, setSavedRevision] = useState<number | null>(null);
  const mutation = useMutation({
    mutationFn: ({
      form,
    }: {
      form: FormData;
      revision: number;
      submission: number;
    }) => {
      const cap = (name: string) => {
        const value = String(form.get(name)).trim();
        return value === "" ? null : Number(value);
      };
      return settingsApi.saveConfig({
        log_level: String(form.get("log_level")),
        limits: {
          daily_usd_global: cap("globalCap"),
          daily_usd_per_project: cap("projectCap"),
          consecutive_failures_before_pause: Number(form.get("failureLimit")),
        },
      });
    },
    onSuccess: (updated, submission) => {
      client.setQueryData(settingsKeys.config, updated);
      if (
        submission.revision === editRevisionRef.current &&
        submission.submission === submissionRef.current
      ) {
        setSavedRevision(submission.revision);
      }
    },
  });
  return (
    <form
      className="flex flex-col gap-0"
      onSubmit={(event) => {
        event.preventDefault();
        setSavedRevision(null);
        mutation.mutate({
          form: new FormData(event.currentTarget),
          revision: editRevisionRef.current,
          submission: ++submissionRef.current,
        });
      }}
      onChange={() => {
        const nextRevision = editRevisionRef.current + 1;
        editRevisionRef.current = nextRevision;
        setEditRevision(nextRevision);
        setSavedRevision(null);
      }}
    >
      <FieldGroup className="gap-0 divide-y divide-border px-4">
        <Field className="min-h-14 py-2.5" orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="settings-global-cap">
              Global daily spend cap
            </FieldLabel>
            <FieldDescription className="text-xs">USD</FieldDescription>
          </FieldContent>
          <Input
            className="w-36"
            id="settings-global-cap"
            name="globalCap"
            type="number"
            min="0"
            step="0.01"
            defaultValue={config.limits.daily_usd_global ?? ""}
            placeholder="Unlimited"
          />
        </Field>
        <Field className="min-h-14 py-2.5" orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="settings-project-cap">
              Default project daily cap
            </FieldLabel>
            <FieldDescription className="text-xs">USD</FieldDescription>
          </FieldContent>
          <Input
            className="w-36"
            id="settings-project-cap"
            name="projectCap"
            type="number"
            min="0"
            step="0.01"
            defaultValue={config.limits.daily_usd_per_project ?? ""}
            placeholder="Unlimited"
          />
        </Field>
        <Field className="min-h-14 py-2.5" orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="settings-failure-limit">
              Failures before auto-pause
            </FieldLabel>
          </FieldContent>
          <Input
            className="w-36"
            id="settings-failure-limit"
            name="failureLimit"
            type="number"
            min="1"
            required
            defaultValue={config.limits.consecutive_failures_before_pause}
          />
        </Field>
        <Field className="min-h-14 py-2.5" orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="settings-log-level">Log level</FieldLabel>
          </FieldContent>
          <NativeSelect
            className="w-36"
            id="settings-log-level"
            name="log_level"
            defaultValue={config.log_level}
          >
            <NativeSelectOption value="error">Error</NativeSelectOption>
            <NativeSelectOption value="warn">Warning</NativeSelectOption>
            <NativeSelectOption value="info">Info</NativeSelectOption>
            <NativeSelectOption value="debug">Debug</NativeSelectOption>
            <NativeSelectOption value="trace">Trace</NativeSelectOption>
          </NativeSelect>
        </Field>
      </FieldGroup>
      <ErrorNotice error={mutation.error} />
      <div className="flex min-h-12 flex-wrap items-center gap-3 border-t bg-muted/20 px-4 py-2">
        <Button size="sm" type="submit" disabled={mutation.isPending}>
          {mutation.isPending ? "Saving…" : "Save settings"}
        </Button>
        {savedRevision === editRevision ? (
          <Badge variant="secondary" role="status">
            Settings saved.
          </Badge>
        ) : null}
      </div>
    </form>
  );
}
