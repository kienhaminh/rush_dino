import { useRef } from "react";
import { useQuery } from "@tanstack/react-query";
import { LottieAvatar } from "../agents/AgentAvatar";
import mascotAnimation from "../../../../assets/mascot/head.lottie.json";
import { dinoStatus } from "./dinoStatus";
import { chatApi, chatKeys, type Conversation } from "./api";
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
    <section className="dino-card" aria-label="Dino status">
      <div className="dino-card-head">
        <span className="dino-card-avatar" data-tone={status.tone}>
          <LottieAvatar data={mascotAnimation} size={52} framed={false} />
        </span>
        <div className="min-w-0">
          <h2>Dino</h2>
          <p role="status" data-tone={status.tone}>
            <span className="dino-card-dot" aria-hidden="true" />
            <span key={status.label} className="chat-state-label">
              {status.label}
              {status.tone === "working" && "…"}
            </span>
          </p>
        </div>
      </div>
      {recent.length > 0 && (
        <div className="dino-card-recent">
          <h3>Recent activity</h3>
          <ul>
            {recent.map((run) => (
              <li key={run.id} title={run.summary ?? undefined}>
                {run.summary}
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}
