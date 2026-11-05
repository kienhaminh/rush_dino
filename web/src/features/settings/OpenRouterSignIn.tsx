import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button, buttonVariants } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { ErrorNotice } from "../../components/AsyncContent";
import { Modal } from "../../components/Modal";
import { settingsApi, settingsKeys } from "./api";
import type { OpenRouterSession } from "./api";

export function OpenRouterSignIn({ onClose }: { onClose: () => void }) {
  const client = useQueryClient();
  const [session, setSession] = useState<OpenRouterSession | null>(null);
  const active = useRef(true);
  const sessionId = useRef<string | null>(null);
  const start = useMutation({
    mutationFn: settingsApi.startOpenRouter,
    onSuccess: async (started) => {
      if (!active.current) {
        await settingsApi.cancelOpenRouter(started.session_id);
        return;
      }
      sessionId.current = started.session_id;
      setSession(started);
    },
  });
  const connection = useQuery({
    queryKey: ["openrouter-sign-in", session?.session_id],
    queryFn: ({ signal }) =>
      settingsApi.openRouterStatus(session!.session_id, signal),
    enabled: !!session,
    refetchInterval: (query) =>
      !query.state.error &&
      (query.state.data?.status === "waiting" || !query.state.data)
        ? 1000
        : false,
    retry: false,
    gcTime: 0,
  });
  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
      if (sessionId.current)
        void settingsApi.cancelOpenRouter(sessionId.current).catch(() => {});
    };
  }, []);
  const connected = connection.data?.status === "connected";
  useEffect(() => {
    if (connected)
      void client.invalidateQueries({ queryKey: settingsKeys.profiles });
  }, [connected, client]);
  const error =
    start.error ??
    connection.error ??
    (connection.data?.status === "failed"
      ? new Error(
          connection.data.message ||
            "OpenRouter sign-in failed. Close this window and try again.",
        )
      : null);
  return (
    <Modal
      title="Sign in to OpenRouter"
      onClose={onClose}
      footer={
        <div className="flex justify-end">
          <Button size="lg" variant="outline" onClick={onClose}>
            {connected ? "Done" : "Cancel"}
          </Button>
        </div>
      }
    >
      <div className="flex flex-col items-start gap-4">
        <p className="text-sm text-muted-foreground">
          {connected
            ? "OpenRouter profile added."
            : "Authorize RushDino in OpenRouter, then return here. Your profile is added automatically."}
        </p>
        {!session ? (
          <Button
            size="lg"
            disabled={start.isPending}
            onClick={() => start.mutate()}
          >
            {start.isPending ? <Spinner data-icon="inline-start" /> : null}
            {start.isPending ? "Preparing…" : "Prepare sign-in"}
          </Button>
        ) : !connected && !error ? (
          <>
            <a
              className={buttonVariants({ variant: "secondary" })}
              href={session.auth_url}
              target="_blank"
              rel="noopener noreferrer"
            >
              Open sign-in page
            </a>
            <p
              role="status"
              className="flex items-center gap-2 text-xs text-muted-foreground"
            >
              <Spinner />
              Waiting for OpenRouter…
            </p>
          </>
        ) : null}
        <ErrorNotice error={error} />
      </div>
    </Modal>
  );
}
