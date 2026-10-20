import { Fragment } from "react";
import { ChevronRight } from "lucide-react";
import { cn } from "@/lib/utils";
import { backendStages, backendSteps } from "./backendScript";
import { lastAt } from "./conversationScript";

const surfaceLabels = {
  desktop: "Mac app",
  web: "Web",
  telegram: "Telegram",
} as const;

/** The stages every turn passes through, with the current one lit. */
export function BackendPipeline({ time }: { time: number }) {
  const current = lastAt(backendSteps, time);
  return (
    <ol className="scenario-pipeline" aria-label="Stages">
      {backendStages.map((stage, index) => {
        const active = current?.stage === stage.id;
        return (
          <Fragment key={stage.id}>
            {index > 0 && (
              <ChevronRight
                size={14}
                aria-hidden="true"
                className="scenario-pipeline-arrow"
              />
            )}
            <li
              className={cn("scenario-stage-node", active && "active")}
              aria-current={active ? "step" : undefined}
            >
              <b>{stage.label}</b>
              <span>{stage.detail}</span>
            </li>
          </Fragment>
        );
      })}
    </ol>
  );
}

/**
 * What the server and the agent have done by `time`, newest last, each step
 * with the code path behind it. Select a step to jump there.
 */
export function BehindTheScenes({
  time,
  onSeek,
}: {
  time: number;
  onSeek: (at: number) => void;
}) {
  const current = lastAt(backendSteps, time);
  const done = backendSteps.filter((step) => time >= step.at);
  return (
    <section className="scenario-backend" aria-labelledby="scenario-backend">
      <h2 id="scenario-backend">Behind the scenes</h2>
      <p className="scenario-backend-intro">
        What the server and the agent do for each message, on the same clock.
        Every turn passes the stages lit above the devices, whichever app it
        came from; only how it arrives and how the reply leaves differ.
      </p>
      <div className="scenario-backend-log">
        <ol>
          {done.map((step) => (
            <li
              key={`${step.at}-${step.title}`}
              className={cn(step === current && "current")}
            >
              <button type="button" onClick={() => onSeek(step.at)}>
                <span className="scenario-event-time">
                  {(step.at / 1000).toFixed(1)} s
                </span>
                <span className="scenario-event-surface">
                  {surfaceLabels[step.surface]}
                </span>
                <span className="scenario-backend-text">
                  <span>
                    {step.title}
                    {step.planned && (
                      <span className="scenario-planned">Planned</span>
                    )}
                  </span>
                  <code>{step.code}</code>
                </span>
              </button>
            </li>
          ))}
        </ol>
      </div>
    </section>
  );
}
