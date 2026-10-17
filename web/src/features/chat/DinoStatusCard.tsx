import { LottieAvatar } from "../agents/AgentAvatar";
import mascotAnimation from "../../../../docs/brand/mascot/pocket-rex.lottie.json";
import { dinoStatus } from "./dinoStatus";
import type { Conversation } from "./api";

/** Dino's profile in the runtime panel: what it is doing now and what it
 * was asked recently. */
export function DinoStatusCard({
  conversation,
}: {
  conversation?: Conversation;
}) {
  const status = dinoStatus(conversation?.activeRun);
  const recent =
    conversation?.messages
      .filter((message) => message.role === "user" && message.content.trim())
      .slice(-3)
      .reverse() ?? [];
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
            {status.label}
            {status.tone === "working" && "…"}
          </p>
        </div>
      </div>
      {recent.length > 0 && (
        <div className="dino-card-recent">
          <h3>Recent activity</h3>
          <ul>
            {recent.map((message) => (
              <li key={message.id} title={message.content}>
                {message.content}
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}
