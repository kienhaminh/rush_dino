import { QuietIcon } from "@/components/QuietIcon";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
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

export function WorkspaceControls({
  showBackground = true,
}: {
  showBackground?: boolean;
}) {
  const state = useAutonomy();
  const change = useSetAutonomy();
  const [backgroundOpen, setBackgroundOpen] = useState(false);
  const off = state.data?.engaged;
  return (
    <>
      <Tooltip>
        <TooltipTrigger
          render={
            <Button
              id="master-switch"
              variant="ghost"
              size="icon-sm"
              role="switch"
              aria-label="Master switch"
              aria-checked={state.data ? !off : false}
              aria-busy={change.isPending}
              disabled={!state.data || change.isPending}
              onClick={() => change.mutate(!off)}
            />
          }
        >
          <QuietIcon
            name={change.isPending ? "refresh" : "power"}
            className={
              change.isPending ? "motion-safe:animate-spin" : undefined
            }
          />
        </TooltipTrigger>
        <TooltipContent side="bottom">
          {change.isPending
            ? "Updating master switch…"
            : state.isError
              ? "Master switch unavailable"
              : !state.data
                ? "Loading master switch…"
                : off
                  ? "Autonomous work is off · Click to turn on"
                  : "Autonomous work is on · Click to turn off"}
        </TooltipContent>
      </Tooltip>
      {showBackground && (
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label="Background work"
          title="Background work"
          onClick={() => setBackgroundOpen(true)}
        >
          <QuietIcon name="list" />
        </Button>
      )}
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
