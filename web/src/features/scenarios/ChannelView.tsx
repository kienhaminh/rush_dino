import { cn } from "@/lib/utils";
import { ThinkingTrace } from "../chat/ThinkingTrace";
import { itemsAt, type Channel } from "./channelScript";
import { direct } from "./conversationScript";
import { traceAt, traceStart } from "./sampleTraces";

// The page clock reads 6:10 PM when the first Telegram message arrives,
// after the Main conversation's turns at 5:40 and 5:52.
const clockStart = (18 * 3600 + 10 * 60) * 1000 - direct.sent;

function clock(at: number) {
  const total = Math.floor((clockStart + at) / 1000);
  const hours = Math.floor(total / 3600) % 24;
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${pad(hours % 12 || 12)}:${pad(Math.floor(total / 60) % 60)}:${pad(total % 60)} ${hours < 12 ? "AM" : "PM"}`;
}

/**
 * A conversation that lives outside the Mac app and the web, such as a
 * Telegram chat or a session the orchestrator runs, read as a log: each
 * message in and out with where it came from, and the trace of each run.
 */
export function ChannelView({
  channel,
  time,
  replay,
}: {
  channel: Channel;
  time: number;
  replay: string;
}) {
  const telegram = channel.via === "Telegram";
  return (
    <div className="scenario-channel" aria-label={`${channel.name} log`}>
      <p className="scenario-channel-log">
        {telegram
          ? "Read only: this chat lives on Telegram. Dino's runs are traced here."
          : "Read only: Dino · orchestrator runs this session."}
      </p>
      {itemsAt(channel, time).map((item) => {
        const key = `${item.kind}-${item.at}`;
        if (item.kind === "log")
          return (
            <p key={key} className="scenario-channel-log">
              <time>{clock(item.at)}</time> {item.text}
            </p>
          );
        if (item.kind === "run")
          return (
            <ThinkingTrace
              key={`${replay}-${item.run.id}`}
              trace={traceAt(
                item.run.spans,
                time - item.run.start,
                `tr_${item.run.id}`,
              )}
              now={traceStart + time - item.run.start}
              className="open"
              thoughts={false}
            />
          );
        if (item.kind === "in")
          return (
            <div
              key={key}
              className={cn(
                "scenario-channel-in",
                item.author !== "You" && item.author !== "Dino" && "other",
              )}
            >
              <p className="scenario-channel-bubble">{item.text}</p>
              <span className="scenario-channel-meta">
                {item.author} · {telegram ? "via Telegram" : "task"} ·{" "}
                <time>{clock(item.at)}</time>
                {item.steers && " · steered the run"}
                {item.reaction != null && time >= item.reaction && " · 👍"}
              </span>
            </div>
          );
        return (
          <div key={key} className="scenario-channel-out">
            <p>{item.text}</p>
            <span className="scenario-channel-meta">
              {telegram ? "Sent to Telegram" : "Reported to Dino"} ·{" "}
              <time>{clock(item.at)}</time>
            </span>
          </div>
        );
      })}
    </div>
  );
}
