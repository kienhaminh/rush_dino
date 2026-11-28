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
      <span className="panel-work-mark" aria-hidden="true">
        {mark === "waiting" ? (
          <StatusDot status="waiting" />
        ) : mark === "done" ? (
          <span className="panel-work-done">
            <Check />
          </span>
        ) : (
          <Spinner />
        )}
      </span>
      <span className="panel-row-text">
        <span title={title}>{title}</span>
        <span>
          {meta}
          {status && <span className="sr-only">, {status}</span>}
        </span>
      </span>
      <ChevronRight aria-hidden="true" />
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
      <div className="panel-box">
        {items.length > 0 && (
          <ul>
            {items.slice(0, visibleCount).map((item) => (
              <li key={`${item.kind}-${item.id}`}>
                {item.kind === "attention" ? (
                  <button
                    type="button"
                    className="panel-row"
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
                  <Link to="/board" className="panel-row">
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
          <ErrorNotice error={error} />
        ) : (
          items.length === 0 && (
            <p className="panel-note">
              {pending ? "Loading work…" : "No work to show."}
            </p>
          )
        )}
        {items.length > visibleCount && (
          <button
            type="button"
            className="panel-more"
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
