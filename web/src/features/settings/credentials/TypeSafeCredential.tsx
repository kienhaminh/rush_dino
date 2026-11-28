import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  ExternalLink,
  MoreHorizontal,
  Pencil,
} from "lucide-react";
import { ProviderLogo } from "@/components/ProviderLogo";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ConnectionIndicator } from "@/components/ui/connection-indicator";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Field, FieldDescription, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ErrorNotice } from "@/components/AsyncContent";
import { Modal } from "@/components/Modal";
import { settingsApi, settingsKeys } from "../api";
import type { Config } from "../api";

function ApiKeyGuide() {
  return (
    <Button
      variant="link"
      size="inline"
      nativeButton={false}
      render={
        <a
          href="https://docs.typesafe.ai/introduction/quickstart"
          target="_blank"
          rel="noopener noreferrer"
        />
      }
    >
      How to get an API key
      <ExternalLink aria-hidden="true" />
    </Button>
  );
}

export function TypeSafeCredential({ config }: { config: Config }) {
  const client = useQueryClient();
  const formId = useId();
  const [editing, setEditing] = useState(false);
  const [key, setKey] = useState("");
  const keySet = !!config.agent?.typesafe_key_set;
  const lastCheck = useQuery({
    queryKey: settingsKeys.typeSafeConnection,
    queryFn: ({ signal }) => settingsApi.typeSafeConnection(signal),
    retry: false,
  });
  const verification = useMutation({
    mutationFn: settingsApi.testTypeSafeConnection,
    onSuccess: async (result) => {
      await client.cancelQueries({ queryKey: settingsKeys.typeSafeConnection });
      client.setQueryData(settingsKeys.typeSafeConnection, result);
    },
  });
  const saveKey = useMutation({
    mutationFn: settingsApi.saveTypeSafeKey,
    onSuccess: async () => {
      setKey("");
      setEditing(false);
      verification.reset();
      await client.cancelQueries({ queryKey: settingsKeys.typeSafeConnection });
      client.setQueryData(settingsKeys.typeSafeConnection, null);
      await Promise.all([
        client.invalidateQueries({ queryKey: settingsKeys.config }),
        client.invalidateQueries({ queryKey: settingsKeys.typeSafeConnection }),
      ]);
    },
  });
  const connected = keySet && !!lastCheck.data?.connected;
  const failed = keySet && lastCheck.data?.connected === false;
  const feedback =
    verification.error ||
    lastCheck.error ||
    (failed ? lastCheck.data?.message : null);
  const openEditor = () => {
    setKey("");
    saveKey.reset();
    setEditing(true);
  };
  return (
    <div role="group" aria-label="TypeSafe">
      <div className="flex min-h-14 min-w-0 items-center justify-between gap-3 py-3 max-sm:flex-wrap">
        <ProviderLogo kind="typesafe" size={20} />
        <div className="min-w-0 flex-1 max-sm:basis-[calc(100%-32px)]">
          <div className="flex flex-wrap items-center gap-2">
            <strong className="m-0 text-sm font-medium break-words">
              TypeSafe
            </strong>
            <span className="text-sm text-subtle-foreground">Jev</span>
            {(connected || verification.isPending) && (
              <ConnectionIndicator
                key={verification.submittedAt}
                checking={verification.isPending && !connected}
                fresh={verification.isSuccess && connected}
                title={
                  lastCheck.data
                    ? `Last tested ${new Date(lastCheck.data.checkedAt).toLocaleString()}.`
                    : undefined
                }
              />
            )}
          </div>
          <div className="mt-0.5 flex flex-wrap items-center gap-2 text-xs break-words text-muted-foreground empty:hidden">
            {verification.isPending ? (
              <span role="status">Testing connection…</span>
            ) : failed ? (
              <Badge variant="destructive">Connection failed</Badge>
            ) : !connected ? (
              <span>{keySet ? "Connection not tested" : "Not connected"}</span>
            ) : null}
          </div>
          <ApiKeyGuide />
        </div>
        <div className="flex flex-none flex-wrap items-center gap-1 max-sm:ml-8">
          {!keySet && (
            <Button variant="secondary" onClick={openEditor}>
              Connect
            </Button>
          )}
          <Button
            variant="secondary"
            aria-label="Test connection for TypeSafe"
            disabled={!keySet || verification.isPending || saveKey.isPending}
            onClick={() => verification.mutate()}
          >
            {verification.isPending ? "Testing…" : "Test connection"}
          </Button>
          {keySet && (
            <DropdownMenu>
              <DropdownMenuTrigger
                render={
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    aria-label="More actions for TypeSafe"
                  />
                }
              >
                <MoreHorizontal />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem
                  disabled={verification.isPending}
                  onClick={openEditor}
                >
                  <Pencil />
                  Edit API key…
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          )}
        </div>
      </div>
      <div
        className={
          feedback
            ? "m-0 flex items-start gap-2 pb-3 pl-8 text-xs break-words text-destructive"
            : "hidden"
        }
        role="alert"
        hidden={!feedback}
      >
        <AlertCircle className="mt-px size-3.5 flex-none" aria-hidden="true" />
        <span>{feedback instanceof Error ? feedback.message : feedback}</span>
      </div>
      {editing && (
        <Modal
          title={keySet ? "Edit TypeSafe" : "Connect TypeSafe"}
          busy={saveKey.isPending}
          onClose={() => setEditing(false)}
          footer={
            <div className="flex justify-end gap-2">
              <Button
                size="lg"
                variant="outline"
                disabled={saveKey.isPending}
                onClick={() => setEditing(false)}
              >
                Cancel
              </Button>
              <Button
                size="lg"
                type="submit"
                form={formId}
                disabled={!key.trim() || saveKey.isPending}
              >
                {saveKey.isPending ? "Saving…" : "Save"}
              </Button>
            </div>
          }
        >
          <form
            id={formId}
            onSubmit={(event) => {
              event.preventDefault();
              if (key.trim()) saveKey.mutate(key.trim());
            }}
          >
            <Field>
              <FieldLabel htmlFor={`${formId}-key`}>API key</FieldLabel>
              <FieldDescription>
                Connect Jev by TypeSafe for decision requests. <ApiKeyGuide />
              </FieldDescription>
              <Input
                id={`${formId}-key`}
                type="password"
                autoComplete="off"
                required
                value={key}
                onChange={(event) => setKey(event.target.value)}
              />
            </Field>
            <ErrorNotice error={saveKey.error} />
          </form>
        </Modal>
      )}
    </div>
  );
}
