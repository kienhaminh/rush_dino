import { cn } from "@/lib/utils";
import {
  laneStatus,
  orchestrate,
  progressMessages,
  sessionLanes,
} from "./conversationScript";

const windowStart = orchestrate.sent - 200;
const windowEnd = orchestrate.summary + 600;
const position = (at: number) =>
  Math.min(
    100,
    Math.max(0, ((at - windowStart) / (windowEnd - windowStart)) * 100),
  );

// The orchestrator's loop. Each step is lit while its `during` ranges hold;
// between them Dino is watching the sessions.
const logic: {
  id: string;
  label: string;
  detail: string;
  during: [number, number][];
}[] = [
  {
    id: "plan",
    label: "Plan",
    detail:
      "Split the job into pieces that can run on their own, and note which piece needs another's result.",
    during: [[orchestrate.sent, orchestrate.plan]],
  },
  {
    id: "tell",
    label: "Tell you the plan",
    detail: "One message before any work starts, so you know what to expect.",
    during: [[orchestrate.plan, orchestrate.spawn]],
  },
  {
    id: "start",
    label: "Start sessions in parallel",
    detail:
      "Each session gets its own conversation, workspace and trace; a piece that needs another's result waits for it.",
    during: [
      [orchestrate.spawn, orchestrate.spawn + 800],
      [orchestrate.changelogDone, orchestrate.notesStart + 600],
    ],
  },
  {
    id: "watch",
    label: "Watch, don't block",
    detail:
      "Dino waits on the sessions, not on you; a session's result can start the next one.",
    during: [],
  },
  {
    id: "answer",
    label: "Answer you any time",
    detail:
      "A message from you mid-run gets an answer from the live status; the sessions keep going.",
    during: [[orchestrate.asked, orchestrate.status + 400]],
  },
  {
    id: "recover",
    label: "Recover on failure",
    detail:
      "When a session fails, tell you, start a session to fix it, then rerun what failed.",
    during: [
      [orchestrate.testsFailed, orchestrate.fixStart + 400],
      [orchestrate.fixDone, orchestrate.rerunStart + 400],
    ],
  },
  {
    id: "report",
    label: "Report and propose",
    detail:
      "Once everything is done, one summary and the next step, such as tagging the release.",
    during: [[orchestrate.rerunDone, windowEnd]],
  },
];

function currentLogic(time: number) {
  if (time < orchestrate.sent || time >= windowEnd) return null;
  return (
    logic.find((step) =>
      step.during.some(([from, to]) => time >= from && time < to),
    )?.id ?? "watch"
  );
}

/**
 * The Telegram orchestrator and the sessions it runs, on the page clock: the
 * logic it follows with the current step lit, then one lane per session.
 */
export function Orchestration({
  time,
  onSeek,
}: {
  time: number;
  onSeek: (at: number) => void;
}) {
  const active = currentLogic(time);
  const playhead = position(time);
  return (
    <section className="scenario-orch" aria-labelledby="scenario-orch">
      <h2 id="scenario-orch">
        Orchestration <span className="scenario-planned">Planned</span>
      </h2>
      <p className="scenario-backend-intro">
        On Telegram, Dino coordinates instead of doing everything in one turn.
        Today it can only hand work to one agent at a time and wait for it
        (delegate), and Telegram hears back once, at the end. Play the
        Orchestrate chapter to watch the loop below.
      </p>
      <ol className="scenario-logic" aria-label="Orchestrator logic">
        {logic.map((step, index) => (
          <li
            key={step.id}
            className={cn(active === step.id && "active")}
            aria-current={active === step.id ? "step" : undefined}
          >
            <span className="scenario-logic-index">{index + 1}</span>
            <b>{step.label}</b>
            <span>{step.detail}</span>
          </li>
        ))}
      </ol>
      <div className="scenario-lanes" role="group" aria-label="Sessions">
        {sessionLanes.map((lane) => {
          const status = laneStatus(lane, time);
          return (
            <div key={lane.id} className="scenario-lane">
              <span className="scenario-lane-name">{lane.name}</span>
              <div className="scenario-lane-track">
                {lane.segments.map((segment) => {
                  const left = position(segment.from);
                  const width = position(segment.to) - left;
                  const fill = Math.min(
                    100,
                    Math.max(
                      0,
                      ((time - segment.from) / (segment.to - segment.from)) *
                        100,
                    ),
                  );
                  return (
                    <button
                      type="button"
                      key={segment.from}
                      className={cn("scenario-lane-bar", segment.state)}
                      style={{ left: `${left}%`, width: `${width}%` }}
                      title={segment.label}
                      aria-label={`${lane.name}: ${segment.label}`}
                      onClick={() => onSeek(segment.from)}
                    >
                      <i style={{ width: `${fill}%` }} />
                    </button>
                  );
                })}
                {lane.id === "dino" &&
                  progressMessages.map((message) => (
                    <button
                      type="button"
                      key={message.id}
                      className={cn(
                        "scenario-lane-message",
                        time >= message.at && "sent",
                      )}
                      style={{ left: `${position(message.at)}%` }}
                      title={message.text}
                      aria-label={`Telegram message: ${message.text}`}
                      onClick={() => onSeek(message.at)}
                    />
                  ))}
                {time >= windowStart && time <= windowEnd && (
                  <span
                    className="scenario-lane-playhead"
                    style={{ left: `${playhead}%` }}
                    aria-hidden="true"
                  />
                )}
              </div>
              <span
                className={cn("scenario-lane-status", status?.state)}
                aria-live="polite"
              >
                {status?.label ?? "Not started"}
              </span>
            </div>
          );
        })}
      </div>
      <p className="scenario-lane-legend">
        <span className="running">Running</span>
        <span className="waiting">Waiting</span>
        <span className="failed">Failed</span>
        <span className="message">Message to you on Telegram</span>
      </p>
    </section>
  );
}
