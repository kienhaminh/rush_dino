import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { MetricsSkeleton } from "./MetricsSkeleton";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  epochKeys,
  epochsApi,
  type EpochDiffResponse,
  type EpochLayerDiff,
  type EpochListItem,
  type NamedDiff,
} from "./epochs-api";

const DEFAULT_CONVERSATION_ID = "desktop";
const numberFormat = new Intl.NumberFormat(undefined, {
  maximumFractionDigits: 0,
});
const currencyFormat = new Intl.NumberFormat(undefined, {
  style: "currency",
  currency: "USD",
  maximumFractionDigits: 4,
});

function formatNumber(value: number | null | undefined) {
  return value == null ? "—" : numberFormat.format(Math.round(value));
}

function formatDelta(value: number | null | undefined) {
  if (value == null) return "—";
  const rounded = Math.round(value);
  if (rounded === 0) return "0";
  return `${rounded > 0 ? "+" : "−"}${numberFormat.format(Math.abs(rounded))}`;
}

function formatMicroUsd(value: number | null | undefined, signed = false) {
  if (value == null) return "—";
  const dollars = Math.abs(value) / 1_000_000;
  if (value === 0) return currencyFormat.format(0);
  const sign = signed ? (value > 0 ? "+" : "−") : value < 0 ? "−" : "";
  return `${sign}${currencyFormat.format(dollars)}`;
}

function formatBoundAt(value: string) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  const day = new Intl.DateTimeFormat(undefined, { day: "numeric" }).format(
    date,
  );
  const month = new Intl.DateTimeFormat(undefined, { month: "short" }).format(
    date,
  );
  const time = new Intl.DateTimeFormat(undefined, {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  }).format(date);
  return `${day} ${month}, ${time}`;
}

function epochLabel(epochId: string) {
  return `Epoch ${epochId.slice(-8)}`;
}

function conversationTitle(id: string, title?: string | null, source?: string) {
  if (id === DEFAULT_CONVERSATION_ID) return "Desktop";
  const readableTitle = title?.trim();
  if (readableTitle) return readableTitle;
  if (source === "desktop") return "Desktop conversation";
  return `Conversation ${id.slice(-8)}`;
}

function RetryMessage({
  label,
  onRetry,
}: {
  label: string;
  onRetry: () => unknown;
}) {
  return (
    <div className="flex flex-wrap items-center gap-3" role="alert">
      <p className="metrics-muted">{label}</p>
      <Button variant="outline" size="sm" onClick={() => void onRetry()}>
        Retry
      </Button>
    </div>
  );
}

export function MetricsEpochs({ active = true }: { active?: boolean }) {
  const [conversationId, setConversationId] = useState(DEFAULT_CONVERSATION_ID);
  const [epochSelection, setEpochSelection] = useState<{
    conversationId: string;
    a: string | null;
    b: string | null;
  }>({ conversationId: DEFAULT_CONVERSATION_ID, a: null, b: null });

  const conversationsQuery = useQuery({
    enabled: active,
    queryKey: epochKeys.conversations,
    queryFn: ({ signal }) => epochsApi.conversations(signal),
  });
  const conversationOptions = [
    { value: DEFAULT_CONVERSATION_ID, label: "Desktop" },
    ...(conversationsQuery.data?.items ?? [])
      .filter((item) => item.id !== DEFAULT_CONVERSATION_ID)
      .map((item) => ({
        value: item.id,
        label: conversationTitle(item.id, item.title, item.source),
      })),
  ];

  const historyQuery = useQuery({
    enabled: active,
    queryKey: epochKeys.history(conversationId),
    queryFn: ({ signal }) => epochsApi.history(conversationId, signal),
  });
  const epochs = historyQuery.data?.items ?? [];
  const defaultA =
    epochs[epochs.length > 1 ? epochs.length - 2 : 0]?.epochId ?? "";
  const defaultB = epochs[epochs.length - 1]?.epochId ?? "";
  const selectionBelongsToConversation =
    epochSelection.conversationId === conversationId;
  const selectedA =
    selectionBelongsToConversation &&
    epochSelection.a &&
    epochs.some((epoch) => epoch.epochId === epochSelection.a)
      ? epochSelection.a
      : defaultA;
  const selectedB =
    selectionBelongsToConversation &&
    epochSelection.b &&
    epochs.some((epoch) => epoch.epochId === epochSelection.b)
      ? epochSelection.b
      : defaultB;

  const diffQuery = useQuery({
    queryKey: epochKeys.diff(conversationId, selectedA, selectedB),
    queryFn: ({ signal }) => epochsApi.diff(selectedA, selectedB, signal),
    enabled: active && Boolean(selectedA && selectedB),
  });
  const currentDiff =
    diffQuery.data?.epochA === selectedA && diffQuery.data.epochB === selectedB
      ? diffQuery.data
      : undefined;

  function selectEpoch(side: "a" | "b", value: string | null) {
    const nextValue = value ?? "";
    setEpochSelection({
      conversationId,
      a: side === "a" ? nextValue : selectedA,
      b: side === "b" ? nextValue : selectedB,
    });
  }

  function changeConversation(value: string | null) {
    if (!value) return;
    setConversationId(value);
    setEpochSelection({ conversationId: value, a: null, b: null });
  }

  return (
    <div className="min-h-0">
      <div className="metrics-epoch-pickers flex flex-wrap items-center gap-x-3 gap-y-2">
        <label className="inline-flex min-w-0 max-w-full items-center gap-2 text-[12.5px]">
          <span className="metrics-muted shrink-0">Conversation</span>
          <Select
            items={conversationOptions}
            value={conversationId}
            onValueChange={changeConversation}
          >
            <SelectTrigger
              size="sm"
              variant="secondary"
              aria-label="Conversation"
              className="w-[220px] max-w-full"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="start">
              <SelectGroup>
                {conversationOptions.map((option) => (
                  <SelectItem key={option.value} value={option.value}>
                    {option.label}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
        </label>
        <label className="inline-flex min-w-0 items-center gap-2 text-[12.5px]">
          <span className="metrics-muted shrink-0">A</span>
          <Select
            items={epochs.map((epoch) => ({
              value: epoch.epochId,
              label: epoch.epochId.slice(-8),
            }))}
            value={selectedA}
            onValueChange={(value) => selectEpoch("a", value)}
            disabled={epochs.length === 0 || historyQuery.isPending}
          >
            <SelectTrigger
              size="sm"
              variant="secondary"
              aria-label="Epoch A"
              className="w-[99px]"
            >
              <SelectValue placeholder="Choose" />
            </SelectTrigger>
            <SelectContent align="start">
              <SelectGroup>
                {epochs.map((epoch) => (
                  <SelectItem key={epoch.epochId} value={epoch.epochId}>
                    {epochOptionLabel(epoch)}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
        </label>
        <label className="inline-flex min-w-0 items-center gap-2 text-[12.5px]">
          <span className="metrics-muted shrink-0">B</span>
          <Select
            items={epochs.map((epoch) => ({
              value: epoch.epochId,
              label: epoch.epochId.slice(-8),
            }))}
            value={selectedB}
            onValueChange={(value) => selectEpoch("b", value)}
            disabled={epochs.length === 0 || historyQuery.isPending}
          >
            <SelectTrigger
              size="sm"
              variant="secondary"
              aria-label="Epoch B"
              className="w-[99px]"
            >
              <SelectValue placeholder="Choose" />
            </SelectTrigger>
            <SelectContent align="start">
              <SelectGroup>
                {epochs.map((epoch) => (
                  <SelectItem key={epoch.epochId} value={epoch.epochId}>
                    {epochOptionLabel(epoch)}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
        </label>
        {conversationsQuery.isPending && (
          <Skeleton
            className="h-4 w-32"
            role="status"
            aria-label="Loading conversation names…"
          />
        )}
        {conversationsQuery.isError && (
          <RetryMessage
            label="Conversation names could not be loaded."
            onRetry={() => conversationsQuery.refetch()}
          />
        )}
      </div>

      <section className="metrics-epoch-history mt-5 min-w-0">
        <h2 className="mb-1 text-[13px] font-semibold">Epoch history</h2>
        {historyQuery.isPending ? (
          <MetricsSkeleton view="epochs" label="Loading epoch history…" />
        ) : historyQuery.isError ? (
          <RetryMessage
            label="Epoch history could not be loaded."
            onRetry={() => historyQuery.refetch()}
          />
        ) : epochs.length === 0 ? (
          <p className="metrics-muted text-sm">
            No epoch history is available for this conversation yet. History
            appears after its prompt context is captured.
          </p>
        ) : (
          <div role="list" aria-label="Epoch history">
            {epochs.map((epoch) => (
              <EpochRow key={epoch.epochId} epoch={epoch} />
            ))}
          </div>
        )}
      </section>

      {epochs.length > 0 &&
        !historyQuery.isError &&
        !historyQuery.isPending && (
          <section className="metrics-epoch-diff mt-9 min-w-0 space-y-3">
            {diffQuery.isError ? (
              <RetryMessage
                label="The selected epoch comparison could not be loaded."
                onRetry={() => diffQuery.refetch()}
              />
            ) : diffQuery.isPending || !currentDiff ? (
              <MetricsSkeleton
                view="compare"
                label="Loading epoch comparison…"
              />
            ) : (
              <EpochDiff diff={currentDiff} />
            )}
          </section>
        )}
    </div>
  );
}

function epochOptionLabel(epoch: EpochListItem) {
  return `${epochLabel(epoch.epochId)} · ${formatBoundAt(epoch.boundAt)}`;
}

function EpochRow({ epoch }: { epoch: EpochListItem }) {
  return (
    <article
      role="listitem"
      className="metrics-epoch-row flex min-w-0 flex-col gap-1 border-t py-[9px] sm:flex-row sm:items-center sm:gap-[14px]"
    >
      <span
        className="metrics-epoch-id min-w-0 break-words text-[12.5px]"
        title={epoch.epochId}
      >
        {epochLabel(epoch.epochId)}
      </span>
      <span className="metrics-epoch-meta metrics-muted min-w-0 break-words text-[12.5px] sm:ml-auto sm:text-right">
        {formatNumber(epoch.staticTokens)} static tokens ·{" "}
        {formatNumber(epoch.skills)} skills · {formatNumber(epoch.agents)}{" "}
        agents · bound {formatBoundAt(epoch.boundAt)}
      </span>
    </article>
  );
}

function EpochDiff({ diff }: { diff: EpochDiffResponse }) {
  const changedLayers = diff.layers.filter((layer) => layer.changed);

  return (
    <div className="metrics-epoch-diff-body flex min-w-0 flex-col gap-3">
      <h2 className="text-[13px] font-semibold">
        {diff.empty ? "No changes" : "Changes"}
      </h2>
      <div className="metrics-epoch-summary flex min-w-0 flex-col gap-1">
        <p className="metrics-muted text-[12px] leading-[1.55]">
          Static prompt {formatNumber(diff.staticTokens.a)} →{" "}
          {formatNumber(diff.staticTokens.b)} tokens (
          {formatDelta(diff.staticTokens.delta)}) · tool set{" "}
          {diff.toolDigestChanged ? "changed" : "unchanged"}
        </p>
        {diff.measured ? (
          <>
            <p className="metrics-muted text-[12px] leading-[1.55]">
              Measured prompt / call{" "}
              {formatDelta(diff.measured.promptTokensPerCall.delta)} · prompt /
              turn {formatDelta(diff.measured.delta.tokensPerTurn.prompt)} ·
              cost / turn{" "}
              {formatMicroUsd(diff.measured.delta.costPerTurnMicroUsd, true)}
            </p>
            {[
              diff.measured.promptTokensPerCall.delta,
              diff.measured.delta.tokensPerTurn.prompt,
              diff.measured.delta.costPerTurnMicroUsd,
            ].some((value) => value == null) && (
              <p className="metrics-muted text-[11px] leading-[1.4]">
                A dash means the server has no value for that measurement or
                denominator.
              </p>
            )}
          </>
        ) : (
          <p className="metrics-muted text-[12px] leading-[1.55]">
            Measured usage is not available for both epochs yet.
          </p>
        )}
      </div>
      <NamedChanges title="Skills" diff={diff.skills} />
      <NamedChanges title="Agents" diff={diff.agents} />
      <LayerChanges layers={changedLayers} />
    </div>
  );
}

function NamedChanges({ title, diff }: { title: string; diff: NamedDiff }) {
  const hasChanges =
    diff.added.length + diff.removed.length + diff.changed.length > 0;

  if (!hasChanges) return null;
  return (
    <section className="metrics-epoch-names min-w-0">
      <h3 className="mb-0.5 text-[13px] font-medium">{title}</h3>
      <ul className="metrics-muted flex min-w-0 flex-col gap-0.5 text-[12px] leading-[1.55]">
        {diff.added.map((item) => (
          <li key={`added:${item.name}`} className="break-words">
            <span aria-hidden="true">+ </span>
            {item.name} ({formatNumber(item.tokens)} tokens)
          </li>
        ))}
        {diff.removed.map((item) => (
          <li key={`removed:${item.name}`} className="break-words">
            <span aria-hidden="true">− </span>
            {item.name} ({formatNumber(item.tokens)} tokens)
          </li>
        ))}
        {diff.changed.map((item) => (
          <li key={`changed:${item.name}`} className="break-words">
            <span aria-hidden="true">~ </span>
            {item.name} ({formatDelta(item.delta)} tokens)
          </li>
        ))}
      </ul>
    </section>
  );
}

function LayerChanges({ layers }: { layers: EpochLayerDiff[] }) {
  if (!layers.length) return null;

  return (
    <section className="metrics-epoch-layers flex min-w-0 flex-col gap-1">
      {layers.map((layer) => (
        <div key={layer.layer} className="metrics-epoch-layer min-w-0">
          <p className="metrics-epoch-layer-title text-[13px] font-medium">
            {layerTitle(layer.layer)}: {formatNumber(layer.tokensA)} →{" "}
            {formatNumber(layer.tokensB)} tokens
          </p>
          {layer.removedLines.map((line, index) => (
            <p
              key={`removed:${index}`}
              className="metrics-epoch-layer-removed break-words whitespace-pre-wrap font-mono text-[12px] leading-[1.55]"
            >
              <span aria-hidden="true">− </span>
              {line}
            </p>
          ))}
          {layer.addedLines.map((line, index) => (
            <p
              key={`added:${index}`}
              className="metrics-epoch-layer-added break-words whitespace-pre-wrap font-mono text-[12px] leading-[1.55]"
            >
              <span aria-hidden="true">+ </span>
              {line}
            </p>
          ))}
          {!layer.addedLines.length && !layer.removedLines.length && (
            <p className="metrics-muted text-[12px] leading-[1.55]">
              The estimated token count changed; line text did not.
            </p>
          )}
        </div>
      ))}
    </section>
  );
}

function layerTitle(layer: string) {
  const titles: Record<string, string> = {
    l1Static: "L1 static",
    l2Slow: "L2 slow",
    l3Fast: "L3 fast",
    project_context: "Project context",
  };
  return titles[layer] ?? layer.replaceAll("_", " ");
}
