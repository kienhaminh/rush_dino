import { useRef } from "react";
import { useQuery } from "@tanstack/react-query";
import { LottieAvatar } from "../agents/AgentAvatar";
import mascotAnimation from "../../../../assets/mascot/head.lottie.json";
import { dinoStatus } from "./dinoStatus";
import { chatApi, chatKeys, type Conversation } from "./api";
import { StatusDot } from "@/components/ui/status-dot";
import "./DinoStatusCard.css";

/** Dino's profile in the runtime panel: what it is doing now and short
 * titles of what it did recently. */
export function DinoStatusCard({
  conversation,
  enabled,
  liveTeammates = 0,
}: {
  conversation?: Conversation;
  enabled: boolean;
  liveTeammates?: number;
}) {
  const status = dinoStatus(conversation?.activeRun, liveTeammates);
  // Runs whose title failed are not asked again, so a failing model is not
  // called on every refresh.
  const untitled = useRef(new Set<string>());
  const runs = useQuery({
    queryKey: chatKeys.recentRuns,
    queryFn: async ({ signal }) => {
      const { items } = await chatApi.recentRuns(signal);
      return Promise.all(
        items.map(async (run) => {
          if (run.summary || untitled.current.has(run.id)) return run;
          try {
            return { ...run, ...(await chatApi.summarizeRun(run.id)) };
          } catch {
            untitled.current.add(run.id);
            return run;
          }
        }),
      );
    },
    enabled,
    refetchInterval: enabled ? 5000 : false,
    refetchIntervalInBackground: false,
  });
  const recent = (runs.data ?? []).filter((run) => run.summary);
  return (
    <>
      <section className="dino-card" aria-label="Dino status">
        <span className="dino-card-avatar" data-tone={status.tone}>
          <LottieAvatar data={mascotAnimation} size={56} framed={false} />
        </span>
        <h2>Dino</h2>
        <p role="status" data-tone={status.tone}>
          <span className="dino-card-dot">
            <StatusDot
              status={
                status.tone === "working"
                  ? "running"
                  : status.tone === "waiting"
                    ? "waiting"
                    : "done"
              }
            />
          </span>
          <span key={status.label} className="chat-state-label">
            {status.label}
            {status.tone === "working" && "…"}
          </span>
        </p>
      </section>
      {recent.length > 0 && (
        <section className="panel-section" aria-label="Recent activity">
          <h3 className="panel-section-label">Recent activity</h3>
          <ul className="panel-box">
            {recent.map((run) => (
              <li
                key={run.id}
                className="panel-row"
                title={run.summary ?? undefined}
              >
                <span className="panel-row-text">
                  <span>{run.summary}</span>
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}
    </>
  );
}
