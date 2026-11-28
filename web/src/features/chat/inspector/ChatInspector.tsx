import { useState, type RefObject } from "react";
import { useQuery } from "@tanstack/react-query";
import { ChevronRight, Clock } from "lucide-react";
import { ErrorNotice } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { Modal } from "@/components/Modal";
import { QuietIcon } from "@/components/QuietIcon";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { AgentLoopsPanel } from "@/features/agents/AgentLoopsPanel";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import { useDeveloperMode } from "@/lib/developerMode";
import { BotContractDialog } from "../bots/BotContractDialog";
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
          className="panel-toggle"
          aria-expanded={!hidden}
          onClick={toggleSuggested}
        >
          {hidden ? "Show" : "Hide"}
        </button>
      }
    >
      {!hidden && (
        <div className="panel-box">
          <button
            type="button"
            className="panel-action"
            aria-haspopup="dialog"
            onClick={() => setRoutinesOpen(true)}
          >
            <Clock aria-hidden="true" />
            Create a routine
            <ChevronRight aria-hidden="true" />
          </button>
        </div>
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
      <div className="panel-box">
        <div className="panel-row cursor-default hover:bg-transparent">
          <QuietIcon name="send" />
          <span className="panel-row-text">
            <span>Telegram</span>
            <span>{status}</span>
          </span>
          <Button
            variant="secondary"
            size="xs"
            aria-haspopup="dialog"
            aria-label={`${action} Telegram`}
            onClick={() => setTelegramOpen(true)}
          >
            {action}
          </Button>
        </div>
      </div>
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
  const [contractOpen, setContractOpen] = useState(false);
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
        className="bot-panel-close"
        aria-label="Close panel"
        title="Close panel"
        onClick={onClose}
      >
        <QuietIcon name="close" />
      </button>
      <ScrollArea className="min-h-0 flex-1 overflow-hidden">
        <div className="panel-stack">
          <BotProfilePanel agent={agent} name={name} isDino={isDino} />
          <BotPanelWork
            agentId={agentId}
            agents={agents}
            onNavigate={onNavigate}
          />
          <BotPanelSuggested agentId={agentId} name={name} />
          <BotPanelCommunication agentId={agentId} name={name} />
          <PanelSection title="Setup">
            <div className="panel-box">
              {agent?.id ? (
                <BotModelSettings bot={agent} disabled={turnRunning} />
              ) : (
                <p className="panel-note">
                  {mainBot.isError
                    ? "Bot setup unavailable."
                    : "Loading bot setup…"}
                </p>
              )}
              <button
                type="button"
                className="panel-action"
                aria-haspopup="dialog"
                disabled={!agent?.id}
                onClick={() => setContractOpen(true)}
              >
                <QuietIcon name="pen" />
                Edit contract
                <ChevronRight aria-hidden="true" />
              </button>
            </div>
            <ErrorNotice error={mainBot.error} />
          </PanelSection>
          {isDino && developerMode && (
            <BotPanelDeveloper conversation={conversation} />
          )}
        </div>
      </ScrollArea>
      {contractOpen && agent && (
        <BotContractDialog
          agent={agent}
          onClose={() => setContractOpen(false)}
        />
      )}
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
        className="bot-panel"
      >
        {content}
      </aside>
    )
  );
}
