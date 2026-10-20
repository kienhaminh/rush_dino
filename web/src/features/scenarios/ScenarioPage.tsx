import { useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { ArrowUp, ChevronLeft, Lock, Square } from "lucide-react";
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
import { channels } from "./channelScript";
import { ChannelView } from "./ChannelView";
import { Orchestration } from "./Orchestration";
import { ScenarioBar } from "./ScenarioBar";
import { scenarioMarks } from "./timelineMarks";
import { StoryReplay } from "./StoryReplay";
import { useScenario } from "./useScenario";
import "./ScenarioPage.css";

/** Whether `time` falls inside a story's run, from send to last word. */
function running(time: number, sent: number, story: typeof desktopStory) {
  return time >= sent && time < sent + storyTimes(story).end;
}

/** A message box; while Dino runs, its send button turns into Stop. */
/** Whether Dino is answering in the Main conversation. */
function mainRunning(time: number) {
  return (
    running(time, desktopSent, desktopStory) || running(time, webSent, webStory)
  );
}

function Composer({
  text,
  placeholder,
  running = false,
  onStop,
  readOnly = false,
}: {
  text: string;
  placeholder: string;
  running?: boolean;
  onStop?: () => void;
  /** A conversation you answer elsewhere has no send button. */
  readOnly?: boolean;
}) {
  return (
    <div className="scenario-composer" aria-label="Composer">
      <span className={cn("scenario-composer-text", !text && "empty")}>
        {text || placeholder}
        {text && <i className="scenario-caret" aria-hidden="true" />}
      </span>
      {readOnly ? null : running && onStop ? (
        <button
          type="button"
          className="scenario-send stop"
          aria-label="Stop"
          onClick={onStop}
        >
          <Square size={11} fill="currentColor" />
        </button>
      ) : (
        <span
          className={cn("scenario-send", text && "ready")}
          aria-hidden="true"
        >
          <ArrowUp size={14} />
        </span>
      )}
    </div>
  );
}

/** The Main conversation: the Mac app and the web chat both render it. */
function MainConversation({
  time,
  replay,
  children,
}: {
  time: number;
  replay: string;
  children?: ReactNode;
}) {
  return (
    <div className="scenario-chat">
      <div className="scenario-chat-inner">
        <StoryReplay
          story={desktopStory}
          time={time - desktopSent}
          replay={replay}
          layout="open"
          latest={time < webSent}
        />
        <StoryReplay
          story={webStory}
          time={time - webSent}
          replay={replay}
          layout="open"
        />
        {children}
      </div>
    </div>
  );
}

/** The conversations a wide surface lists, and which are working at `time`. */
function conversationRows(time: number) {
  return [
    { id: "main", name: "Main", visible: true, live: mainRunning(time) },
    {
      id: "direct",
      name: "Telegram · Direct",
      visible: time >= direct.sent,
      live:
        (time >= direct.sent && time < direct.reply) ||
        (time >= orchestrate.sent && time < orchestrate.summary),
    },
    // Sessions the Telegram orchestrator starts show under its chat.
    ...sessionLanes.slice(1).map((lane) => {
      const status = laneStatus(lane, time);
      return {
        id: lane.id,
        name: `↳ ${lane.name}`,
        visible: status != null,
        live: status?.state === "running",
      };
    }),
    {
      id: "group",
      name: "Telegram · Release team",
      visible: time >= group.sent,
      live: time >= group.sent && time < group.reply,
    },
  ];
}

/** The visible conversations, and the one you picked while it is visible. */
/** The Telegram chat a conversation lives in; sessions run from Direct. */
function telegramChatOf(id: string): TelegramPick {
  if (id === "main") return null;
  return id === "group" ? "group" : "direct";
}

type TelegramPick = "direct" | "group" | null;

function useConversation(time: number, onOpen: (id: string) => void) {
  const rows = conversationRows(time).filter((row) => row.visible);
  const [chosen, setChosen] = useState("main");
  const selected = rows.some((row) => row.id === chosen) ? chosen : "main";
  const name =
    selected === "main"
      ? "Main conversation"
      : rows.find((row) => row.id === selected)!.name.replace("↳ ", "");
  const choose = (id: string) => {
    setChosen(id);
    onOpen(id);
  };
  return { rows, selected, name, choose };
}

/**
 * Main, or a conversation that lives elsewhere: a Telegram chat or a
 * session, read as its log with the trace of each run Dino does.
 */
function ConversationPane({
  id,
  surface,
  time,
  replay,
  onStop,
}: {
  id: string;
  surface: Surface;
  time: number;
  replay: string;
  onStop: () => void;
}) {
  const channel = channels[id];
  if (!channel)
    return (
      <>
        <MainConversation time={time} replay={replay} />
        <Composer
          text={draftAt(surface, time)}
          placeholder="Message Dino"
          running={mainRunning(time)}
          onStop={onStop}
        />
      </>
    );
  return (
    <>
      <div className="scenario-chat">
        <div className="scenario-chat-inner">
          <ChannelView channel={channel} time={time} replay={replay} />
        </div>
      </div>
      <Composer
        text=""
        placeholder={
          channel.via === "Telegram"
            ? "Reply from Telegram"
            : "Dino runs this session"
        }
        readOnly
      />
    </>
  );
}

function DesktopSurface({
  time,
  replay,
  onStop,
  onOpen,
}: {
  time: number;
  replay: string;
  onStop: () => void;
  /** Opening a Telegram chat here opens it on the phone too. */
  onOpen: (id: string) => void;
}) {
  const { rows, selected, name, choose } = useConversation(time, onOpen);
  return (
    <figure className="scenario-surface">
      <figcaption>
        Mac app <span>{name}</span>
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
            {rows.map((row) => (
              <button
                type="button"
                key={row.id}
                aria-pressed={row.id === selected}
                className={cn(
                  "scenario-mac-row",
                  row.id === selected && "selected",
                  row.live && "live",
                )}
                onClick={() => choose(row.id)}
              >
                {row.name}
              </button>
            ))}
          </nav>
          <div className="scenario-mac-main">
            <ConversationPane
              id={selected}
              surface="desktop"
              time={time}
              replay={replay}
              onStop={onStop}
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
  onOpen,
}: {
  time: number;
  replay: string;
  onStop: () => void;
  /** Opening a Telegram chat here opens it on the phone too. */
  onOpen: (id: string) => void;
}) {
  const { rows, selected, name, choose } = useConversation(time, onOpen);
  return (
    <figure className="scenario-surface">
      <figcaption>
        Web <span>{name}</span>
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
        {rows.length > 1 && (
          <div
            className="scenario-web-tabs"
            role="group"
            aria-label="Conversations"
          >
            {rows.map((row) => (
              <button
                type="button"
                key={row.id}
                aria-pressed={row.id === selected}
                className={cn(row.live && "live")}
                onClick={() => choose(row.id)}
              >
                {row.name.replace("↳ ", "")}
              </button>
            ))}
          </div>
        )}
        <ConversationPane
          id={selected}
          surface="web"
          time={time}
          replay={replay}
          onStop={onStop}
        />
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

/** The Telegram chat the scenario is typing and sending in at this time. */
function scenarioChat(time: number): "direct" | "group" {
  return time >= group.start && time < orchestrate.start ? "group" : "direct";
}

type PhonePick = { chat: TelegramPick; during: "direct" | "group" };

function PhoneSurface({ time, pick }: { time: number; pick: PhonePick }) {
  // The phone shows the chat you opened on the Mac app or the web, until
  // the scenario moves on to send in another chat; then it follows that one.
  // A draft is typed only into the chat it is sent in.
  const active = scenarioChat(time);
  const visible = conversationRows(time).some(
    (row) => row.visible && row.id === pick.chat,
  );
  const shown =
    pick.chat && visible && pick.during === active ? pick.chat : active;
  const chat = telegramChats[shown];
  return (
    <figure className="scenario-surface">
      <figcaption>
        Telegram <span>{chat.name}</span>
      </figcaption>
      <div className="scenario-phone">
        <TelegramThread chat={chat} time={time} />
        <Composer
          text={shown === active ? draftAt("telegram", time) : ""}
          placeholder="Message"
        />
      </div>
    </figure>
  );
}

export function ScenarioPage() {
  const scenario = useScenario(conversationEnd);
  const { time } = scenario;
  const replay = String(scenario.run);
  const chapter = lastAt(chapters, time);
  const [pick, setPick] = useState<PhonePick>({
    chat: null,
    during: "direct",
  });
  const openOnPhone = (id: string) =>
    setPick({ chat: telegramChatOf(id), during: scenarioChat(time) });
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
        The Mac app and the web share the Main conversation; Telegram has its
        own. A Telegram run that needs a decision asks in the chat, and your
        next message answers it; progress messages and parallel sessions are
        planned. Components live in the <Link to="/ui-kit">UI kit</Link>.
      </p>
      <div className="scenario-controls">
        <ScenarioBar scenario={scenario} marks={scenarioMarks}>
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
      </div>
      <div className="scenario-stage">
        <DesktopSurface
          time={time}
          replay={replay}
          onStop={scenario.pause}
          onOpen={openOnPhone}
        />
        <WebSurface
          time={time}
          replay={replay}
          onStop={scenario.pause}
          onOpen={openOnPhone}
        />
        <PhoneSurface time={time} pick={pick} />
      </div>
      <Orchestration time={time} onSeek={scenario.seek} />
    </ScrollArea>
  );
}
