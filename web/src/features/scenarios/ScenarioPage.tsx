import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import { ArrowUp, ChevronLeft, Lock } from "lucide-react";
import { PageHeading } from "@/components/PageHeading";
import { ScrollArea } from "@/components/ui/scroll-area";
import { cn } from "@/lib/utils";
import {
  chapters,
  conversationEnd,
  desktopSent,
  desktopStory,
  direct,
  draftAt,
  events,
  group,
  lastAt,
  laneStatus,
  orchestrate,
  sessionLanes,
  telegramChats,
  webSent,
  webStory,
  type Surface,
  type TelegramChat,
} from "./conversationScript";
import { storyTimes } from "./sampleTraces";
import { BackendPipeline, BehindTheScenes } from "./BehindTheScenes";
import { Orchestration } from "./Orchestration";
import { ScenarioBar } from "./ScenarioBar";
import { StoryReplay } from "./StoryReplay";
import { useScenario } from "./useScenario";
import "./ScenarioPage.css";

const surfaceLabels: Record<Surface, string> = {
  desktop: "Mac app",
  web: "Web",
  telegram: "Telegram",
};

const seconds = (ms: number) => `${(ms / 1000).toFixed(1)} s`;

/** Whether `time` falls inside a story's run, from send to last word. */
function running(time: number, sent: number, story: typeof desktopStory) {
  return time >= sent && time < sent + storyTimes(story).end;
}

function Composer({
  text,
  placeholder,
}: {
  text: string;
  placeholder: string;
}) {
  return (
    <div className="scenario-composer" aria-label="Composer">
      <span className={cn("scenario-composer-text", !text && "empty")}>
        {text || placeholder}
        {text && <i className="scenario-caret" aria-hidden="true" />}
      </span>
      <span className={cn("scenario-send", text && "ready")} aria-hidden="true">
        <ArrowUp size={14} />
      </span>
    </div>
  );
}

/** The Main conversation: the Mac app and the web chat both render it. */
function MainConversation({
  time,
  replay,
  onStop,
  children,
}: {
  time: number;
  replay: string;
  onStop: () => void;
  children?: ReactNode;
}) {
  return (
    <div className="scenario-chat">
      <div className="scenario-chat-inner">
        <StoryReplay
          story={desktopStory}
          time={time - desktopSent}
          replay={replay}
          onStop={onStop}
          layout="open"
        />
        <StoryReplay
          story={webStory}
          time={time - webSent}
          replay={replay}
          onStop={onStop}
          layout="open"
        />
        {children}
      </div>
    </div>
  );
}

function DesktopSurface({
  time,
  replay,
  onStop,
}: {
  time: number;
  replay: string;
  onStop: () => void;
}) {
  const mainLive =
    running(time, desktopSent, desktopStory) ||
    running(time, webSent, webStory);
  const rows = [
    { name: "Main", visible: true, live: mainLive, selected: true },
    {
      name: "Telegram · Direct",
      visible: time >= direct.sent,
      live:
        (time >= direct.sent && time < direct.reply) ||
        (time >= orchestrate.sent && time < orchestrate.summary),
      selected: false,
    },
    // Sessions the Telegram orchestrator starts show under its chat.
    ...sessionLanes.slice(1).map((lane) => {
      const status = laneStatus(lane, time);
      return {
        name: `↳ ${lane.name}`,
        visible: status != null,
        live: status?.state === "running",
        selected: false,
      };
    }),
    {
      name: "Telegram · Release team",
      visible: time >= group.sent,
      live: time >= group.sent && time < group.reply,
      selected: false,
    },
  ];
  return (
    <figure className="scenario-surface">
      <figcaption>
        Mac app <span>Main conversation</span>
      </figcaption>
      <div className="scenario-mac">
        <div className="scenario-mac-titlebar">
          <span className="scenario-lights" aria-hidden="true">
            <i />
            <i />
            <i />
          </span>
          RushDino
        </div>
        <div className="scenario-mac-body">
          <nav className="scenario-mac-sidebar" aria-label="Conversations">
            <p>Conversations</p>
            {rows
              .filter((row) => row.visible)
              .map((row) => (
                <span
                  key={row.name}
                  className={cn(
                    "scenario-mac-row",
                    row.selected && "selected",
                    row.live && "live",
                  )}
                >
                  {row.name}
                </span>
              ))}
          </nav>
          <div className="scenario-mac-main">
            <MainConversation time={time} replay={replay} onStop={onStop} />
            <Composer
              text={draftAt("desktop", time)}
              placeholder="Message Dino"
            />
          </div>
        </div>
      </div>
    </figure>
  );
}

function WebSurface({
  time,
  replay,
  onStop,
}: {
  time: number;
  replay: string;
  onStop: () => void;
}) {
  return (
    <figure className="scenario-surface">
      <figcaption>
        Web <span>Main conversation</span>
      </figcaption>
      <div className="scenario-browser">
        <div className="scenario-browser-bar">
          <span className="scenario-lights" aria-hidden="true">
            <i />
            <i />
            <i />
          </span>
          <span className="scenario-address">
            <Lock size={11} aria-hidden="true" />
            localhost:3001/#/chat
          </span>
        </div>
        <MainConversation time={time} replay={replay} onStop={onStop} />
        <Composer text={draftAt("web", time)} placeholder="Message Dino" />
      </div>
    </figure>
  );
}

function TelegramThread({ chat, time }: { chat: TelegramChat; time: number }) {
  const typing = chat.typing.some(([from, to]) => time >= from && time < to);
  const silent = chat === telegramChats.group && time >= group.silent;
  return (
    <>
      <div className="scenario-tg-header">
        <ChevronLeft size={18} aria-hidden="true" />
        <span className="scenario-tg-avatar" aria-hidden="true">
          {chat.name[0]}
        </span>
        <span className="scenario-tg-title">
          <b>{chat.name}</b>
          <span className={cn(typing && "typing")}>
            {typing ? "RushDino is typing…" : chat.status}
          </span>
        </span>
      </div>
      <div className="scenario-chat scenario-tg-chat">
        <div className="scenario-chat-inner">
          {chat.messages
            .filter((message) => time >= message.at)
            .map((message) => (
              <div
                key={message.id}
                className={cn("scenario-tg-message", message.from)}
              >
                <p className="scenario-tg-bubble">
                  {message.author && <b>{message.author}</b>}
                  {message.text}
                </p>
                {message.planned && (
                  <span className="scenario-planned">Planned</span>
                )}
                {message.reaction != null && time >= message.reaction && (
                  <span className="scenario-tg-reaction" aria-label="Reacted">
                    👍
                  </span>
                )}
                {message.from === "teammate" && silent && (
                  <p className="scenario-tg-note">
                    Not addressed to RushDino, so it stays silent
                  </p>
                )}
              </div>
            ))}
          {typing && (
            <div className="scenario-tg-message dino">
              <p
                className="scenario-tg-bubble scenario-tg-dots"
                aria-label="Typing"
              >
                <i />
                <i />
                <i />
              </p>
            </div>
          )}
        </div>
      </div>
    </>
  );
}

function PhoneSurface({ time }: { time: number }) {
  const chat =
    time >= group.start && time < orchestrate.start
      ? telegramChats.group
      : telegramChats.direct;
  return (
    <figure className="scenario-surface">
      <figcaption>
        Telegram <span>{chat.name}</span>
      </figcaption>
      <div className="scenario-phone">
        <TelegramThread chat={chat} time={time} />
        <Composer text={draftAt("telegram", time)} placeholder="Message" />
      </div>
    </figure>
  );
}

export function ScenarioPage() {
  const scenario = useScenario(conversationEnd);
  const { time } = scenario;
  const replay = String(scenario.run);
  const chapter = lastAt(chapters, time);
  const current = lastAt(events, time);
  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Scenarios",
        className: "page scenario-page",
        role: "region",
      }}
    >
      <PageHeading
        title="Scenarios"
        subtitle="One conversation with Dino across the Mac app, the web and Telegram, replayed on one clock. All data is sample data."
      />
      <p className="scenario-intro">
        The Mac app and the web chat read the same Main conversation, so a turn
        sent from one shows up in the other. On Telegram, Dino also acts as an
        orchestrator: it splits a bigger job into sessions that run in parallel,
        keeps you posted, and answers you while they work (planned). Telegram
        gets its own conversation, a 👍 and “typing…” instead of steps, and
        plain-text replies. When a Telegram run needs a decision, Dino asks in
        the chat and your next message tells it what to do, so you never need
        the computer; that part is planned (today the bot sends a notice and the
        question waits in the desktop app). The Mac app is drawn with web
        components, so its frame is an approximation. Components live in the{" "}
        <Link to="/ui-kit">UI kit</Link>.
      </p>
      <div className="scenario-controls">
        <ScenarioBar scenario={scenario}>
          <div className="scenario-chapters" role="group" aria-label="Chapters">
            {chapters.map((item) => (
              <button
                key={item.id}
                type="button"
                aria-pressed={chapter?.id === item.id}
                onClick={() => scenario.seek(item.at)}
              >
                {item.label}
              </button>
            ))}
          </div>
        </ScenarioBar>
        <BackendPipeline time={time} />
      </div>
      <div className="scenario-stage">
        <DesktopSurface time={time} replay={replay} onStop={scenario.pause} />
        <WebSurface time={time} replay={replay} onStop={scenario.pause} />
        <PhoneSurface time={time} />
      </div>
      <Orchestration time={time} onSeek={scenario.seek} />
      <BehindTheScenes time={time} onSeek={scenario.seek} />
      <section className="scenario-events" aria-labelledby="scenario-events">
        <h2 id="scenario-events">What happens</h2>
        <ol>
          {events.map((event) => (
            <li
              key={`${event.at}-${event.text}`}
              className={cn(
                time >= event.at ? "past" : "future",
                event === current && "current",
              )}
            >
              <button type="button" onClick={() => scenario.seek(event.at)}>
                <span className="scenario-event-time">{seconds(event.at)}</span>
                <span className={cn("scenario-event-surface", event.surface)}>
                  {surfaceLabels[event.surface]}
                </span>
                {event.text}
                {event.planned && (
                  <span className="scenario-planned">Planned</span>
                )}
              </button>
            </li>
          ))}
        </ol>
      </section>
    </ScrollArea>
  );
}
