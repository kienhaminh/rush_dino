import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { request } from "../lib/http";
import { Modal } from "../components/Modal";
import { ErrorNotice } from "../components/AsyncContent";
import { BackgroundWorkDialog } from "../features/background-work/BackgroundWorkDialog";

type AutonomyState = { engaged: boolean; changedBy: string | null };
const autonomyKey = ["system", "kill-switch"];

function useAutonomy() {
  return useQuery({
    queryKey: autonomyKey,
    queryFn: ({ signal }) =>
      request<AutonomyState>("/api/system/kill-switch", { signal }),
    refetchInterval: 5000,
  });
}

function useSetAutonomy() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (engaged: boolean) =>
      request<AutonomyState>("/api/system/kill-switch", {
        method: "POST",
        body: { engaged, source: "api" },
      }),
    onSuccess: (state) => {
      client.setQueryData(autonomyKey, state);
    },
  });
}

export function AutonomyBanner() {
  const state = useAutonomy();
  const change = useSetAutonomy();
  if (!state.data?.engaged) return null;
  return (
    <Alert role="status">
      <AlertDescription>
        Autonomous work is off. Chat still works.
      </AlertDescription>
      <Button
        variant="outline"
        size="sm"
        disabled={change.isPending}
        onClick={() => change.mutate(false)}
      >
        Turn on
      </Button>
      <ErrorNotice error={change.error} />
    </Alert>
  );
}

export function WorkspaceControls() {
  const state = useAutonomy();
  const change = useSetAutonomy();
  const [backgroundOpen, setBackgroundOpen] = useState(false);
  const off = state.data?.engaged;
  return (
    <>
      <Button
        id="master-switch"
        variant="outline"
        role="switch"
        aria-label="Master switch"
        aria-checked={state.data ? !off : false}
        disabled={!state.data || change.isPending}
        onClick={() => change.mutate(!off)}
        className="h-6 shrink-0 gap-1.5 rounded-full bg-card/60 px-2 text-xs font-normal text-muted-foreground"
      >
        <span
          className={
            off
              ? "size-1 shrink-0 rounded-full bg-destructive"
              : "size-1 shrink-0 rounded-full bg-emerald-600"
          }
        />
        <span>
          <span className="hidden sm:inline">Master switch · </span>
          {change.isPending
            ? "Updating…"
            : state.isError
              ? "Unavailable"
              : state.data
                ? off
                  ? "Off"
                  : "On"
                : "Loading…"}
        </span>
      </Button>
      <Button
        variant="ghost"
        size="icon-sm"
        aria-label="Background work"
        title="Background work"
        onClick={() => setBackgroundOpen(true)}
      >
        <QuietIcon name="list" />
      </Button>
      {change.isError && (
        <Modal
          title="Unable to change master switch"
          onClose={() => change.reset()}
        >
          <ErrorNotice error={change.error} />
        </Modal>
      )}
      {backgroundOpen && (
        <BackgroundWorkDialog onClose={() => setBackgroundOpen(false)} />
      )}
    </>
  );
}
