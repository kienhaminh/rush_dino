import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { parseFormattedNumber } from "@/lib/numberFormat";
import { AsyncContent, EmptyState, ErrorNotice } from "@/components/AsyncContent";
import { AgentLoopCard } from "./AgentLoopCard";
import { agentsApi, agentKeys } from "./api";
import type { Agent, AgentLoop } from "./api";
import { LoopFormCard } from "./LoopFormCard";
import {
  detectPreset,
  PRESET_CRON,
  type SchedulePreset,
} from "./loopSchedule";

export function AgentLoopsPanel({
  agentId,
  agents = [],
}: {
  agentId?: string;
  agents?: Agent[];
}) {
  const formId = useId();
  const [formOpen, setFormOpen] = useState(false);
  const [editingLoop, setEditingLoop] = useState<AgentLoop | null>(null);
  const [preset, setPreset] = useState<SchedulePreset>("daily_morning");
  const [timezone, setTimezone] = useState<"local" | "UTC">("local");
  const [quietIfEmpty, setQuietIfEmpty] = useState(false);
  const [busyLoopId, setBusyLoopId] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [expandedHistoryId, setExpandedHistoryId] = useState<string | null>(
    null,
  );

  const client = useQueryClient();
  const loopsQuery = useQuery({
    queryKey: agentKeys.loops(agentId),
    queryFn: ({ signal }) => agentsApi.listLoops(agentId, signal),
    refetchInterval: 5000,
    refetchIntervalInBackground: false,
  });

  const invalidateLoops = async () => {
    await Promise.all([
      client.invalidateQueries({ queryKey: ["agent-loops"] }),
      client.invalidateQueries({ queryKey: ["agent-loop-runs"] }),
      client.invalidateQueries({ queryKey: agentKeys.all }),
    ]);
  };

  const openCreate = () => {
    setEditingLoop(null);
    setPreset("daily_morning");
    setTimezone("local");
    setQuietIfEmpty(false);
    setFormOpen(true);
  };

  const openEdit = (loop: AgentLoop) => {
    setEditingLoop(loop);
    setPreset(detectPreset(loop));
    setTimezone(loop.timezone === "UTC" ? "UTC" : "local");
    setQuietIfEmpty(Boolean(loop.quietIfEmpty));
    setFormOpen(true);
  };

  const saveMutation = useMutation({
    mutationFn: (form: FormData) => {
      const targetAgent = agentId ?? String(form.get("agentId") ?? "").trim();
      const name = String(form.get("name") ?? "").trim();
      const prompt = String(form.get("prompt") ?? "").trim();
      const modelTier = String(form.get("modelTier") ?? "").trim();
      const presetCron = PRESET_CRON[preset];
      const intervalRaw = parseFormattedNumber(form.get("intervalSecs")) ?? 300;
      const cronRaw = presetCron ?? String(form.get("cronExpr") ?? "").trim();
      const isCron = preset !== "interval";

      if (editingLoop) {
        return agentsApi.updateLoop(editingLoop.id, {
          name,
          prompt,
          intervalSecs: isCron ? null : intervalRaw,
          cronExpr: isCron ? cronRaw : null,
          modelTier: modelTier || null,
          timezone,
          quietIfEmpty,
        });
      }

      return agentsApi.createLoop({
        agentId: targetAgent,
        name,
        prompt,
        intervalSecs: isCron ? undefined : intervalRaw,
        cronExpr: isCron ? cronRaw : undefined,
        modelTier: modelTier || undefined,
        timezone,
        quietIfEmpty,
      });
    },
    onSuccess: async () => {
      setFormOpen(false);
      setEditingLoop(null);
      await invalidateLoops();
    },
  });

  const toggleMutation = useMutation({
    mutationFn: async (loop: AgentLoop) => {
      setBusyLoopId(loop.id);
      return agentsApi.updateLoop(loop.id, { enabled: !loop.enabled });
    },
    onSettled: () => setBusyLoopId(null),
    onSuccess: invalidateLoops,
  });

  const runMutation = useMutation({
    mutationFn: async (id: string) => {
      setBusyLoopId(id);
      return agentsApi.runLoop(id);
    },
    onSettled: () => setBusyLoopId(null),
    onSuccess: invalidateLoops,
  });

  const deleteMutation = useMutation({
    mutationFn: async (id: string) => {
      setBusyLoopId(id);
      return agentsApi.deleteLoop(id);
    },
    onSettled: () => {
      setBusyLoopId(null);
      setConfirmDeleteId(null);
    },
    onSuccess: invalidateLoops,
  });

  const loops = loopsQuery.data?.items ?? [];
  const availableAgents = agentId
    ? [{ id: agentId, name: agentId === "main" ? "Dino" : agentId }]
    : agents.map((a) => ({ id: a.id, name: a.name }));

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-base font-medium">Routines</h2>
          <p className="text-sm text-muted-foreground">
            Scheduled jobs dispatched into this bot&apos;s inbox when due.
          </p>
        </div>
        <Button
          type="button"
          size="sm"
          variant="outline"
          disabled={!agentId && availableAgents.length === 0}
          onClick={() => {
            if (formOpen) {
              setFormOpen(false);
              setEditingLoop(null);
            } else {
              openCreate();
            }
          }}
        >
          {formOpen ? "Close" : "New routine"}
        </Button>
      </div>

      {formOpen ? (
        <LoopFormCard
          formId={formId}
          agentId={agentId}
          availableAgents={availableAgents}
          editingLoop={editingLoop}
          preset={preset}
          timezone={timezone}
          quietIfEmpty={quietIfEmpty}
          pending={saveMutation.isPending}
          error={saveMutation.error}
          onPresetChange={setPreset}
          onTimezoneChange={setTimezone}
          onQuietChange={setQuietIfEmpty}
          onCancel={() => {
            setFormOpen(false);
            setEditingLoop(null);
          }}
          onSubmit={(form) => saveMutation.mutate(form)}
        />
      ) : null}

      <ErrorNotice
        error={
          toggleMutation.error ?? runMutation.error ?? deleteMutation.error
        }
      />

      <AsyncContent
        pending={loopsQuery.isPending}
        error={loopsQuery.error}
        retry={loopsQuery.refetch}
      >
        {loops.length ? (
          <div className="flex flex-col gap-2">
            {loops.map((loop) => (
              <AgentLoopCard
                key={loop.id}
                loop={loop}
                showAgentBadge={!agentId}
                rowBusy={busyLoopId === loop.id}
                historyOpen={expandedHistoryId === loop.id}
                confirmingDelete={confirmDeleteId === loop.id}
                onRun={() => runMutation.mutate(loop.id)}
                onEdit={() => openEdit(loop)}
                onToggle={() => toggleMutation.mutate(loop)}
                onToggleHistory={() =>
                  setExpandedHistoryId((cur) =>
                    cur === loop.id ? null : loop.id,
                  )
                }
                onRequestDelete={() => setConfirmDeleteId(loop.id)}
                onConfirmDelete={() => deleteMutation.mutate(loop.id)}
                onCancelDelete={() => setConfirmDeleteId(null)}
              />
            ))}
          </div>
        ) : (
          <EmptyState
            title="No routines yet"
            description="Add a routine to run scheduled checks or briefings automatically."
          />
        )}
      </AsyncContent>
    </div>
  );
}
