import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldContent,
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
import type { Config } from "./api";
import { useDeveloperMode } from "./developerMode";

const logLevels = [
  { value: "error", label: "Error" },
  { value: "warn", label: "Warning" },
  { value: "info", label: "Info" },
  { value: "debug", label: "Debug" },
  { value: "trace", label: "Trace" },
];

export function SettingsForm({ config }: { config: Config }) {
  const client = useQueryClient();
  const developerMode = useDeveloperMode();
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
      return settingsApi.saveConfig({
        // Log level is a Developer mode field; when hidden it keeps its value.
        log_level: String(form.get("log_level") ?? config.log_level),
        limits: {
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
  const markEdited = () => {
    const nextRevision = editRevisionRef.current + 1;
    editRevisionRef.current = nextRevision;
    setEditRevision(nextRevision);
    setSavedRevision(null);
  };
  return (
    <form
      className="flex flex-col gap-0"
      aria-label="Runtime settings"
      onSubmit={(event) => {
        event.preventDefault();
        setSavedRevision(null);
        mutation.mutate({
          form: new FormData(event.currentTarget),
          revision: editRevisionRef.current,
          submission: ++submissionRef.current,
        });
      }}
      onChange={markEdited}
    >
      <FieldGroup spacing="none" variant="divided">
        <Field density="compact-row" orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="settings-failure-limit">
              Failures before auto-pause
            </FieldLabel>
          </FieldContent>
          <Input
            className="w-36 shrink-0"
            density="compact"
            align="end"
            id="settings-failure-limit"
            name="failureLimit"
            type="number"
            min="1"
            required
            defaultValue={config.limits.consecutive_failures_before_pause}
          />
        </Field>
        {developerMode && (
          <Field density="compact-row" orientation="horizontal">
            <FieldContent>
              <FieldLabel htmlFor="settings-log-level">Log level</FieldLabel>
            </FieldContent>
            <Select
              items={logLevels}
              name="log_level"
              defaultValue={config.log_level}
              onValueChange={markEdited}
            >
              <SelectTrigger
                className="w-36 shrink-0"
                size="sm"
                id="settings-log-level"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup>
                  {logLevels.map(({ value, label }) => (
                    <SelectItem key={value} value={value}>
                      {label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </Field>
        )}
      </FieldGroup>
      <ErrorNotice error={mutation.error} />
      <div className="settings-save-row">
        <Button size="lg" type="submit" disabled={mutation.isPending}>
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
