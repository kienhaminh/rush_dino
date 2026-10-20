import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button, buttonVariants } from "@/components/ui/button";
import { Field, FieldDescription, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { ErrorNotice } from "../../components/AsyncContent";
import { Modal } from "../../components/Modal";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";
import { clearProviderConnectionCheck } from "./connection-status";
import { signInUrl } from "./subscriptionSignIn";

// Nothing in the browser listens on OpenAI's localhost callback, so its page may not load;
// the address bar still holds the code.
const PASTE_HELP: Record<string, string> = {
  openai:
    "After you sign in, the browser opens a localhost page that may not load. Copy the full address from its address bar and paste it here.",
  anthropic: "After you sign in, copy the code Claude shows and paste it here.",
};

export function ProviderSignIn({
  profile,
  onClose,
}: {
  profile: ProviderProfile;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const [redirect, setRedirect] = useState("");
  const start = useMutation({
    mutationFn: async () => {
      const started = await settingsApi.startProfileSignIn(profile.id);
      const url = signInUrl(profile.provider_kind, started.auth_url);
      if (!url)
        throw new Error("The provider returned an unsupported sign-in URL.");
      return { sessionId: started.session_id, url };
    },
    onSuccess: () => setRedirect(""),
  });
  const complete = useMutation({
    mutationFn: () =>
      settingsApi.completeProfileSignIn(
        profile.id,
        start.data!.sessionId,
        redirect.trim(),
      ),
    onSuccess: async () => {
      clearProviderConnectionCheck(profile.id);
      client.removeQueries({ queryKey: settingsKeys.connection(profile.id) });
      await client.invalidateQueries({ queryKey: settingsKeys.profiles });
    },
  });
  const connected = complete.isSuccess;
  const busy = start.isPending || complete.isPending;
  return (
    <Modal
      title={`Sign in to ${profile.name} again`}
      busy={busy}
      onClose={onClose}
      footer={
        <div className="flex justify-end gap-2">
          <Button variant="outline" disabled={busy} onClick={onClose}>
            {connected ? "Done" : "Cancel"}
          </Button>
          {start.data && !connected ? (
            <Button
              disabled={busy || !redirect.trim()}
              onClick={() => complete.mutate()}
            >
              {complete.isPending ? <Spinner data-icon="inline-start" /> : null}
              {complete.isPending ? "Connecting…" : "Connect"}
            </Button>
          ) : null}
        </div>
      }
    >
      <div className="flex flex-col items-start gap-4">
        <p className="text-sm text-muted-foreground">
          {connected
            ? "Signed in. Test the connection to confirm it works."
            : "Sign in with your subscription account to replace this profile's saved sign-in."}
        </p>
        {connected ? null : !start.data ? (
          <Button disabled={busy} onClick={() => start.mutate()}>
            {start.isPending ? <Spinner data-icon="inline-start" /> : null}
            {start.isPending ? "Preparing…" : "Prepare sign-in"}
          </Button>
        ) : (
          <>
            <a
              className={buttonVariants({ variant: "secondary" })}
              href={start.data.url}
              target="_blank"
              rel="noopener noreferrer"
            >
              Open sign-in page
            </a>
            <Field>
              <FieldLabel htmlFor="provider-sign-in-redirect">
                Redirect URL or code
              </FieldLabel>
              <Input
                id="provider-sign-in-redirect"
                value={redirect}
                autoComplete="off"
                spellCheck={false}
                disabled={complete.isPending}
                onChange={(event) => setRedirect(event.target.value)}
              />
              <FieldDescription>
                {PASTE_HELP[profile.provider_kind]}
              </FieldDescription>
            </Field>
          </>
        )}
        <ErrorNotice error={start.error ?? complete.error} />
        {complete.error ? (
          <Button
            variant="ghost"
            size="sm"
            disabled={busy}
            onClick={() => {
              complete.reset();
              start.mutate();
            }}
          >
            Start again
          </Button>
        ) : null}
      </div>
    </Modal>
  );
}
