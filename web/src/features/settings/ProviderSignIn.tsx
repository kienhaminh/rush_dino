import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Field, FieldDescription, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { ErrorNotice } from "../../components/AsyncContent";
import { Modal } from "../../components/Modal";
import { settingsApi, settingsKeys } from "./api";
import type { ProviderProfile } from "./api";
import { signInUrl } from "./subscriptionSignIn";

// When RushDino could not take OpenAI's localhost callback (another app holds the port, or
// the browser runs on another machine), that page may not load; its address still holds the code.
const PASTE_HELP: Record<string, string> = {
  openai:
    "If the localhost page after sign-in doesn't load, copy the full address from its address bar and paste it here.",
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
    mutationFn: async (popup: Window | null) => {
      if (!popup)
        throw new Error(
          "Allow pop-ups for RushDino, then click Sign in again.",
        );
      try {
        const started = await settingsApi.startProfileSignIn(profile.id);
        const url = signInUrl(profile.provider_kind, started.auth_url);
        if (!url)
          throw new Error("The provider returned an unsupported sign-in URL.");
        popup.location.replace(url);
        return {
          sessionId: started.session_id,
          listening: started.callback_listening,
        };
      } catch (error) {
        popup.close();
        throw error;
      }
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
      client.removeQueries({ queryKey: settingsKeys.connection(profile.id) });
      await Promise.all([
        client.invalidateQueries({ queryKey: settingsKeys.profiles }),
        client.invalidateQueries({ queryKey: settingsKeys.usage }),
      ]);
    },
  });
  function signIn() {
    // Reserve the tab during the click, before awaiting the OAuth session.
    const popup = window.open("about:blank", "_blank");
    if (popup) popup.opener = null;
    complete.reset();
    start.mutate(popup);
  }
  // RushDino takes the redirect itself where it can; the paste field stays as a fallback.
  const callback = useQuery({
    queryKey: ["profile-sign-in", profile.id, start.data?.sessionId],
    queryFn: ({ signal }) =>
      settingsApi.profileSignInStatus(
        profile.id,
        start.data!.sessionId,
        signal,
      ),
    enabled: !!start.data?.listening && !complete.isSuccess,
    refetchInterval: (query) =>
      !query.state.error &&
      (query.state.data?.status ?? "waiting") === "waiting"
        ? 1500
        : false,
    retry: false,
    gcTime: 0,
  });
  const callbackStatus = callback.data?.status;
  useEffect(() => {
    if (callbackStatus !== "connected") return;
    client.removeQueries({ queryKey: settingsKeys.connection(profile.id) });
    void client.invalidateQueries({ queryKey: settingsKeys.profiles });
    void client.invalidateQueries({ queryKey: settingsKeys.usage });
  }, [callbackStatus, client, profile.id]);
  const connected = complete.isSuccess || callbackStatus === "connected";
  const callbackFailed =
    callbackStatus === "failed"
      ? new Error(callback.data?.message || "Sign-in didn't finish.")
      : null;
  const busy = start.isPending || complete.isPending;
  return (
    <Modal
      title={`Sign in to ${profile.name} again`}
      busy={busy}
      onClose={onClose}
      footer={
        <div className="flex justify-end gap-2">
          <Button size="lg" variant="outline" disabled={busy} onClick={onClose}>
            {connected ? "Done" : "Cancel"}
          </Button>
          {start.data && !connected ? (
            <Button
              size="lg"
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
          <Button size="lg" disabled={busy} onClick={signIn}>
            {start.isPending ? <Spinner data-icon="inline-start" /> : null}
            {start.isPending ? "Preparing…" : "Sign in"}
          </Button>
        ) : (
          <>
            {start.data.listening && !callbackFailed ? (
              <p
                className="flex items-center gap-2 text-sm text-muted-foreground"
                role="status"
              >
                <Spinner />
                Waiting for browser sign-in…
              </p>
            ) : null}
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
        <ErrorNotice error={start.error ?? complete.error ?? callbackFailed} />
        {start.data && (complete.error || callbackFailed) ? (
          <Button variant="ghost" size="lg" disabled={busy} onClick={signIn}>
            Sign in
          </Button>
        ) : null}
      </div>
    </Modal>
  );
}
