import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Check, ChevronRight } from "lucide-react";
import { ErrorNotice } from "@/components/AsyncContent";
import { Spinner } from "@/components/ui/spinner";
import { StatusDot } from "@/components/ui/status-dot";
import type { Agent } from "@/features/agents/api";
import { boardApi, boardKeys } from "@/features/board/api";
import { agentName, statusLabel } from "@/features/board/taskMeta";
import { AttentionDialog } from "@/components/attention/AttentionDialog";
import { attentionApi, attentionKeys } from "@/lib/attentionApi";
import { PanelSection } from "../inspector/PanelSection";
import { workItems } from "./workItems";

const pageSize = 5;
const workRowClass =
  "flex w-full min-w-0 cursor-pointer items-center gap-2.5 px-3 py-2.5 text-left text-sm font-normal leading-5 text-foreground no-underline transition-colors duration-150 ease-out hover:bg-muted focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring";

function WorkRowContent({
  title,
  meta,
  mark,
  status,
}: {
  title: string;
  meta: string;
  mark: ReturnType<typeof workItems>[number]["mark"];
  status?: string;
}) {
  return (
    <>
      <span
        className="mt-0.5 grid size-4 flex-none place-items-center self-start text-icon"
        aria-hidden="true"
      >
        {mark === "waiting" ? (
          <StatusDot status="waiting" />
        ) : mark === "done" ? (
          <span className="grid size-3.5 place-items-center rounded-full bg-success-fill text-signal-foreground">
            <Check className="size-3" />
          </span>
        ) : (
          <Spinner />
        )}
      </span>
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate" title={title}>
          {title}
        </span>
        <span className="truncate text-xs text-subtle-foreground">
          {meta}
          {status && <span className="sr-only">, {status}</span>}
        </span>
      </span>
      <ChevronRight
        className="size-4 flex-none text-icon"
        aria-hidden="true"
      />
    </>
  );
}

export function BotPanelWork({
  agentId,
  agents,
  onNavigate,
}: {
  agentId: string;
  agents: ReadonlyMap<string, Agent>;
  onNavigate: () => void;
}) {
  const [visibleCount, setVisibleCount] = useState(pageSize);
  const [attentionOpen, setAttentionOpen] = useState(false);
  const isDino = agentId === "main";
  const tasks = useQuery({
    queryKey: boardKeys.all,
    queryFn: ({ signal }) => boardApi.list(signal),
    refetchInterval: 5000,
  });
  const attention = useQuery({
    queryKey: attentionKeys.all,
    queryFn: ({ signal }) => attentionApi.get(signal),
    enabled: isDino,
    refetchInterval: isDino ? 5000 : false,
    retry: 1,
  });
  const items = workItems(
    tasks.data?.items ?? [],
    attention.data?.items ?? [],
    agentId,
  );
  const pending = tasks.isPending || (isDino && attention.isPending);
  const error = tasks.error ?? (isDino ? attention.error : null);

  return (
    <PanelSection title="Work">
      <div className="flex flex-col overflow-hidden rounded-xl border border-border bg-card">
        {items.length > 0 && (
          <ul className="divide-y divide-border/50">
            {items.slice(0, visibleCount).map((item) => (
              <li key={`${item.kind}-${item.id}`}>
                {item.kind === "attention" ? (
                  <button
                    type="button"
                    className={workRowClass}
                    aria-haspopup="dialog"
                    onClick={() => setAttentionOpen(true)}
                  >
                    <WorkRowContent
                      title={item.title}
                      meta="Waiting on you"
                      mark={item.mark}
                    />
                  </button>
                ) : (
                  <Link to="/board" className={workRowClass}>
                    <WorkRowContent
                      title={item.title}
                      meta={
                        isDino
                          ? item.task.assignedAgent
                            ? agentName(item.task.assignedAgent, agents)
                            : "Unassigned"
                          : statusLabel(item.task.status)
                      }
                      mark={item.mark}
                      status={
                        isDino ? statusLabel(item.task.status) : undefined
                      }
                    />
                  </Link>
                )}
              </li>
            ))}
          </ul>
        )}
        {error ? (
          <div className="px-3 py-2.5">
            <ErrorNotice error={error} />
          </div>
        ) : (
          items.length === 0 && (
            <p className="px-3 py-2.5 text-sm text-muted-foreground">
              {pending ? "Loading work…" : "No work to show."}
            </p>
          )
        )}
        {items.length > visibleCount && (
          <button
            type="button"
            className="w-full cursor-pointer border-t border-border/50 px-3 py-2 text-center text-sm font-normal text-muted-foreground transition-colors duration-150 ease-out hover:bg-muted focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
            onClick={() => setVisibleCount((count) => count + pageSize)}
          >
            Show more
          </button>
        )}
      </div>
      {attentionOpen && (
        <AttentionDialog
          data={attention.data}
          isPending={attention.isPending}
          error={attention.error}
          onClose={() => setAttentionOpen(false)}
          onNavigate={onNavigate}
        />
      )}
    </PanelSection>
  );
}
