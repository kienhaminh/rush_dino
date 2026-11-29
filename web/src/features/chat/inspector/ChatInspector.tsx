import { useState, type RefObject } from "react";
import { useQuery } from "@tanstack/react-query";
import { ChevronRight, Clock } from "lucide-react";
import { ErrorNotice } from "@/components/AsyncContent";
import { Modal } from "@/components/Modal";
import { QuietIcon } from "@/components/QuietIcon";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { AgentLoopsPanel } from "@/features/agents/AgentLoopsPanel";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import { useDeveloperMode } from "@/lib/developerMode";
import { BotModelSettings } from "../bots/BotModelSettings";
import { BotPanelDeveloper } from "../bots/BotPanelDeveloper";
import { BotPanelWork } from "../bots/BotPanelWork";
import { BotProfilePanel } from "../bots/BotProfilePanel";
import { BotTelegramDialog } from "../bots/BotTelegramDialog";
import { PanelSection } from "./PanelSection";
import type { Conversation } from "../api";

const suggestedKey = "rushdino-web-hide-bot-suggestions-v1";

function readSuggestedHidden() {
  try {
    return localStorage.getItem(suggestedKey) === "true";
  } catch {
    return false;
  }
}

function BotPanelSuggested({
  agentId,
  name,
}: {
  agentId: string;
  name: string;
}) {
  const [hidden, setHidden] = useState(readSuggestedHidden);
  const [routinesOpen, setRoutinesOpen] = useState(false);

  function toggleSuggested() {
    setHidden(!hidden);
    try {
      if (hidden) localStorage.removeItem(suggestedKey);
      else localStorage.setItem(suggestedKey, "true");
    } catch {
      // The toggle still works in this panel when storage is unavailable.
    }
  }

  return (
    <PanelSection
      title="Suggested"
      action={
        <button
          type="button"
          className="cursor-pointer bg-transparent text-sm font-normal text-subtle-foreground hover:text-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
          aria-expanded={!hidden}
          onClick={toggleSuggested}
        >
          {hidden ? "Show" : "Hide"}
        </button>
      }
    >
      {!hidden && (
        <button
          type="button"
          className="flex w-full min-w-0 cursor-pointer items-center gap-2.5 rounded-xl border border-border bg-card px-3 py-2.5 text-left text-foreground transition-colors duration-150 ease-out hover:bg-muted focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
          aria-haspopup="dialog"
          onClick={() => setRoutinesOpen(true)}
        >
          <Clock className="size-4 flex-none text-icon" aria-hidden="true" />
          <span className="min-w-0 flex-1 truncate text-sm font-normal leading-5">
            Create a routine
          </span>
          <ChevronRight
            className="size-4 flex-none text-icon"
            aria-hidden="true"
          />
        </button>
      )}
      {routinesOpen && (
        <Modal
          title={`${name} routines`}
          onClose={() => setRoutinesOpen(false)}
        >
          <AgentLoopsPanel agentId={agentId} />
        </Modal>
      )}
    </PanelSection>
  );
}

function BotPanelCommunication({
  agentId,
  name,
}: {
  agentId: string;
  name: string;
}) {
  const [telegramOpen, setTelegramOpen] = useState(false);
  const telegramQuery = useQuery({
    queryKey: agentKeys.telegram(agentId),
    queryFn: ({ signal }) => agentsApi.getTelegram(agentId, signal),
    retry: false,
    refetchInterval: 10000,
  });
  const telegram = telegramQuery.data;
  const status =
    telegram?.state === "connected" && telegram.botUsername
      ? `Connected · @${telegram.botUsername}`
      : telegram?.state === "pairing" && telegram.botUsername
        ? `Waiting to pair · @${telegram.botUsername}`
        : `Chat with ${name} outside the app`;
  const action =
    telegram?.state === "connected"
      ? "Manage"
      : telegram?.state === "pairing"
        ? "Pair"
        : "Connect";

  return (
    <PanelSection title="Communication">
      <button
        type="button"
        className="flex w-full min-w-0 cursor-pointer items-center gap-2.5 rounded-xl border border-border bg-card px-3 py-2.5 text-left text-foreground transition-colors duration-150 ease-out hover:bg-muted focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
        aria-haspopup="dialog"
        aria-label={`${action} Telegram`}
        onClick={() => setTelegramOpen(true)}
      >
        <QuietIcon name="send" className="size-4 flex-none text-icon" />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-sm font-normal leading-5">
            Telegram
          </span>
          <span className="truncate text-xs text-subtle-foreground">
            {status}
          </span>
        </span>
        <ChevronRight className="size-4 flex-none text-icon" aria-hidden="true" />
      </button>
      {telegramOpen && (
        <BotTelegramDialog
          agentId={agentId}
          name={name}
          onClose={() => setTelegramOpen(false)}
        />
      )}
    </PanelSection>
  );
}

function BotPanel({
  agentId,
  peer,
  agents,
  conversation,
  onClose,
  onNavigate,
}: {
  agentId: string;
  peer?: Agent;
  agents: ReadonlyMap<string, Agent>;
  conversation?: Conversation;
  onClose: () => void;
  onNavigate: () => void;
}) {
  const isDino = agentId === "main";
  const developerMode = useDeveloperMode();
  const mainBot = useQuery({
    queryKey: agentKeys.main,
    queryFn: ({ signal }) => agentsApi.getMain(signal),
    enabled: isDino,
    refetchInterval: isDino ? 5000 : false,
    retry: false,
  });
  const agent = isDino ? mainBot.data : peer;
  const name = isDino ? "Dino" : (peer?.name ?? agentId);
  // Dino's setup waits for its turn to finish; a peer bot's applies to its next run.
  const turnRunning = isDino && Boolean(conversation?.activeRun);

  return (
    <>
      <button
        type="button"
        className="absolute top-3 right-3 z-1 grid size-7 cursor-pointer place-items-center rounded-full border border-border bg-card text-icon hover:bg-muted focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
        aria-label="Close panel"
        title="Close panel"
        onClick={onClose}
      >
        <QuietIcon name="close" />
      </button>
      <ScrollArea className="min-h-0 flex-1 overflow-hidden">
        <div className="flex flex-col gap-4 px-4 pt-3 pb-4">
          <BotProfilePanel agent={agent} name={name} isDino={isDino} />
          <BotPanelWork
            agentId={agentId}
            agents={agents}
            onNavigate={onNavigate}
          />
          <BotPanelSuggested agentId={agentId} name={name} />
          <BotPanelCommunication agentId={agentId} name={name} />
          <PanelSection title="Setup">
            <div className="flex flex-col rounded-xl border border-border bg-card p-1">
              {agent?.id ? (
                <BotModelSettings bot={agent} disabled={turnRunning} />
              ) : (
                <p className="p-2 text-sm text-muted-foreground">
                  {mainBot.isError
                    ? "Bot setup unavailable."
                    : "Loading bot setup…"}
                </p>
              )}
              {agent?.spaceOwner ? (
                <p className="p-2 text-xs text-muted-foreground">
                  Managed by the {agent.spaceOwner} Space.
                </p>
              ) : null}
            </div>
            <ErrorNotice error={mainBot.error} />
          </PanelSection>
          {isDino && developerMode && (
            <BotPanelDeveloper conversation={conversation} />
          )}
        </div>
      </ScrollArea>
    </>
  );
}

export function ChatInspector({
  open,
  isMobile,
  agentId,
  peer,
  agents,
  conversation,
  triggerRef,
  onClose,
}: {
  open: boolean;
  isMobile: boolean;
  agentId: string;
  peer?: Agent;
  agents: ReadonlyMap<string, Agent>;
  conversation?: Conversation;
  triggerRef: RefObject<HTMLButtonElement | null>;
  onClose: () => void;
}) {
  const name = agentId === "main" ? "Dino" : (peer?.name ?? agentId);
  const content = open && (
    <BotPanel
      agentId={agentId}
      peer={peer}
      agents={agents}
      conversation={conversation}
      onClose={onClose}
      onNavigate={() => {
        if (isMobile) onClose();
      }}
    />
  );

  if (isMobile) {
    return (
      <Sheet
        open={open}
        onOpenChange={(value) => {
          if (!value) onClose();
        }}
      >
        <SheetContent
          id="chat-runtime-status"
          size="sm"
          showCloseButton={false}
          finalFocus={triggerRef}
        >
          <SheetTitle className="sr-only">About {name}</SheetTitle>
          {content}
        </SheetContent>
      </Sheet>
    );
  }

  return (
    open && (
      <aside
        id="chat-runtime-status"
        aria-label={`About ${name}`}
        className="relative flex min-h-0 min-w-0 flex-none basis-[300px] border-l border-hair bg-background"
      >
        {content}
      </aside>
    )
  );
}
