import { useIsMobile } from "@/hooks/use-mobile";
import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { useNavigate, useOutletContext } from "react-router-dom";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { ScrollArea } from "@/components/ui/scroll-area";
import { useQuery } from "@tanstack/react-query";
import { settingsApi, settingsKeys } from "../settings/api";
import {
  NativeSelect,
  NativeSelectOption,
} from "@/components/ui/native-select";
import {
  Field,
  FieldGroup,
  FieldLabel,
  FieldDescription,
} from "@/components/ui/field";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
  PopoverTitle,
} from "@/components/ui/popover";
import {
  InputGroup,
  InputGroupTextarea,
  InputGroupAddon,
  InputGroupButton,
} from "@/components/ui/input-group";
import {
  useMessageScroller,
  MessageScrollerProvider,
  MessageScroller,
  MessageScrollerViewport,
  MessageScrollerContent,
  MessageScrollerItem,
  MessageScrollerButton,
} from "@/components/ui/message-scroller";
import { Marker, MarkerContent } from "@/components/ui/marker";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import { AutonomyBanner, WorkspaceControls } from "../../app/WorkspaceControls";
import type { WorkspaceContext } from "../../app/WorkspaceLayout";
import { useChat } from "./useChat";
import { EmptyChatState } from "./EmptyChatState";
import {
  ActiveTurn,
  FailureBubble,
  TracedAgentTurn,
  UserTurn,
} from "./TurnView";
import { turnLayout } from "./turnLayout";
import { useTurnTrace } from "./useTurnTrace";
import { QuestionForm } from "./QuestionForm";
import { ChatInspector } from "./ChatInspector";
import { maxSelectedSkills, SkillPicker } from "./SkillPicker";
import type { ChatSkill, Message } from "./api";

const draftKey = "rushdino-web-draft-v2";
const legacyDraftKey = "rushdino-web-draft-v1";
type ComposerDraft = {
  version: 2;
  text: string;
  selectedSkills: string[];
};
type ChatModelChoice = { profileId: string; model: string | null };

function readComposerDraft(): ComposerDraft {
  try {
    const saved = sessionStorage.getItem(draftKey);
    if (saved) {
      const parsed: unknown = JSON.parse(saved);
      if (
        typeof parsed === "object" &&
        parsed !== null &&
        "version" in parsed &&
        parsed.version === 2 &&
        "text" in parsed &&
        typeof parsed.text === "string" &&
        "selectedSkills" in parsed &&
        Array.isArray(parsed.selectedSkills) &&
        parsed.selectedSkills.every((skill) => typeof skill === "string")
      ) {
        return {
          version: 2,
          text: parsed.text,
          selectedSkills: parsed.selectedSkills,
        };
      }
    }
    return {
      version: 2,
      text: sessionStorage.getItem(legacyDraftKey) ?? "",
      selectedSkills: [],
    };
  } catch {
    return { version: 2, text: "", selectedSkills: [] };
  }
}

function saveComposerDraft(text: string, selectedSkills: string[]) {
  try {
    sessionStorage.setItem(
      draftKey,
      JSON.stringify({ version: 2, text, selectedSkills }),
    );
    sessionStorage.removeItem(legacyDraftKey);
  } catch {
    /* Keep the composer usable when browser storage is unavailable. */
  }
}

export function ChatPage() {
  const navigate = useNavigate();
  const workspace = useOutletContext<WorkspaceContext | null>();
  const {
    conversation,
    profiles,
    config,
    saveModelChoice,
    runs,
    submit,
    abort,
  } = useChat();
  const [savedDraft] = useState(readComposerDraft);
  const [draft, setDraft] = useState(savedDraft.text);
  const [sendScrollRequest, setSendScrollRequest] = useState(0);
  const [modelChoice, setModelChoice] = useState<ChatModelChoice | null>(null);
  const [selectedSkills, setSelectedSkills] = useState(
    savedDraft.selectedSkills,
  );
  const [skillSearch, setSkillSearch] = useState("");
  const isMobile = useIsMobile(1280);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [mobileInspectorOpen, setMobileInspectorOpen] = useState(false);
  const inspectorVisible = isMobile ? mobileInspectorOpen : inspectorOpen;
  const closeInspector = () =>
    isMobile ? setMobileInspectorOpen(false) : setInspectorOpen(false);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.altKey && event.metaKey && event.code === "Digit0") {
        event.preventDefault();
        if (isMobile) setMobileInspectorOpen((value) => !value);
        else setInspectorOpen((value) => !value);
      } else if (
        event.key === "Escape" &&
        inspectorVisible &&
        !document.querySelector('[role="dialog"]')
      ) {
        if (isMobile) setMobileInspectorOpen(false);
        else setInspectorOpen(false);
        document
          .querySelector<HTMLButtonElement>(
            '[aria-controls="chat-runtime-status"]',
          )
          ?.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [isMobile, inspectorVisible]);
  const [modelPickerOpen, setModelPickerOpen] = useState(false);
  const [skillPickerOpen, setSkillPickerOpen] = useState(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const composerRef = useRef<HTMLDivElement>(null);
  const skillCommandRange = useRef<{ start: number; end: number } | null>(null);
  const changeSkillPickerOpen = (open: boolean) => {
    const textarea = textareaRef.current;
    if (open && !skillCommandRange.current && textarea) {
      const start = textarea.selectionStart;
      const end = textarea.selectionEnd;
      setDraft((value) => value.slice(0, start) + "/" + value.slice(end));
      skillCommandRange.current = { start, end: start + 1 };
      requestAnimationFrame(() => {
        textarea.focus();
        textarea.setSelectionRange(start + 1, start + 1);
      });
    } else if (!open && skillCommandRange.current) {
      const { start, end } = skillCommandRange.current;
      setDraft((value) => value.slice(0, start) + value.slice(end));
      skillCommandRange.current = null;
      requestAnimationFrame(() => {
        textarea?.focus();
        textarea?.setSelectionRange(start, start);
      });
    }
    setSkillSearch("");
    setSkillPickerOpen(open);
  };
  const modelTriggerRef = useRef<HTMLButtonElement>(null);
  const data = conversation.data;
  const activeRun = data?.activeRun;
  const activeTrace = useTurnTrace(activeRun?.traceId, { live: true });
  useEffect(() => {
    saveComposerDraft(draft, selectedSkills);
  }, [draft, selectedSkills]);
  const messages = useMemo(
    () =>
      data?.messages.filter(
        (m) => ["user", "assistant"].includes(m.role) && m.content,
      ) ?? [],
    [data?.messages],
  );
  const lastUserIndex = messages.map((m) => m.role).lastIndexOf("user");
  const layout = useMemo(
    () => turnLayout(messages, activeRun?.traceId),
    [messages, activeRun?.traceId],
  );
  const savedChoice = config.data?.chat_model_choice;
  const choice = modelChoice ?? {
    profileId: savedChoice?.profile_id ?? "",
    model: savedChoice?.model ?? null,
  };
  const chosenProfile = profiles.data?.find((p) => p.id === choice.profileId);
  const activeProfile = chosenProfile ?? profiles.data?.[0];
  const model = chosenProfile ? choice.model : null;
  const modelOverride = model?.trim() ?? "";
  const activeModelName =
    model === null ? activeProfile?.default_model || "" : modelOverride;
  // In auto, sending no model lets Jev pick; the picked model is its fallback.
  const autoModel = config.data?.agent?.effective_model_selection === "auto";
  const latest = runs.data?.items[0];
  const busy = submit.isPending || !!activeRun;
  const canSend =
    !!draft.trim() &&
    !!activeProfile &&
    !!activeModelName &&
    !profiles.isPending &&
    !config.isPending &&
    !config.isError &&
    !saveModelChoice.isPending &&
    !modelChoice &&
    !modelPickerOpen &&
    !skillPickerOpen &&
    !busy;
  const stopRun = () => {
    if (activeRun && !abort.isPending) abort.mutate(activeRun.id);
  };
  async function handleSend(text?: string, skillNames?: string[]) {
    const message = (text ?? draft).trim();
    if (
      !message ||
      !activeProfile ||
      !activeModelName ||
      busy ||
      config.isPending ||
      config.isError ||
      saveModelChoice.isPending ||
      modelChoice ||
      modelPickerOpen ||
      skillPickerOpen
    )
      return;
    try {
      setSendScrollRequest((request) => request + 1);
      await submit.mutateAsync({
        message,
        skillNames: skillNames ?? selectedSkills,
        profileId: activeProfile.id,
        model: autoModel ? undefined : activeModelName,
      });
      if (text === undefined) {
        setDraft("");
        setSelectedSkills([]);
      }
    } catch {
      /* Keep the draft; the mutation error is shown below. */
    }
  }
  const models = useQuery({
    queryKey: settingsKeys.models(activeProfile?.id ?? ""),
    queryFn: ({ signal }) => settingsApi.models(activeProfile!.id, signal),
    enabled: modelPickerOpen && !!activeProfile,
    staleTime: 60_000,
  });
  const modelOptions = [...(models.data ?? [])];
  for (const id of [activeProfile?.default_model, activeModelName]) {
    if (id && !modelOptions.some((option) => option.id === id))
      modelOptions.push({ id, name: id });
  }
  const selectModelChoice = (next: ChatModelChoice) => {
    setModelChoice(next);
    saveModelChoice.mutate(
      { profile_id: next.profileId, model: next.model },
      { onSettled: () => setModelChoice(null) },
    );
  };
  const changeModelPickerOpen = (open: boolean) => {
    setModelPickerOpen(open);
    if (open && !saveModelChoice.isPending) saveModelChoice.reset();
  };
  const handleSendAgain = () => {
    const last = [...messages].reverse().find((m) => m.role === "user");
    if (last) {
      void handleSend(
        last.content,
        latest?.selectedSkills?.map((skill) => skill.name) ?? [],
      );
    }
  };
  const addSkill = (skill: ChatSkill) => {
    if (!skill.enabled) return;
    setSelectedSkills((current) => {
      if (current.includes(skill.name) || current.length >= maxSelectedSkills)
        return current;
      return [...current, skill.name];
    });
    changeSkillPickerOpen(false);
  };
  const removeSkill = (name: string) => {
    setSelectedSkills((current) => current.filter((skill) => skill !== name));
  };
  const pickDraft = (text: string) => {
    setDraft(text);
    textareaRef.current?.focus();
  };
  return (
    <div className="chat-workspace flex min-h-0 flex-1">
      <div className="chat-main relative flex min-w-0 min-h-0 flex-1 flex-col">
        <h1 className="sr-only">Dino conversation</h1>
        <header className="quiet-header chat-toolbar flex shrink-0 items-center">
          {workspace && (
            <Button
              variant="ghost"
              size="icon-sm"
              className={workspace.sidebarCollapsed ? "" : "md:hidden"}
              aria-label="Toggle sidebar"
              onClick={workspace.toggleSidebar}
            >
              <QuietIcon name="side" />
            </Button>
          )}

          <div className="chat-toolbar-actions ml-auto flex items-center">
            <Badge variant="secondary" role="status" className="sr-only">
              {abort.isPending
                ? "Stopping…"
                : submit.isPending
                  ? "Submitting…"
                  : activeRun
                    ? activeRun.state.replaceAll("_", " ")
                    : "Ready"}
            </Badge>
            <WorkspaceControls showBackground={false} />
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label={
                inspectorVisible ? "Hide runtime status" : "Show runtime status"
              }
              title="Runtime status (⌥⌘0)"
              aria-controls="chat-runtime-status"
              aria-expanded={inspectorVisible}
              onClick={() =>
                isMobile
                  ? setMobileInspectorOpen((v) => !v)
                  : setInspectorOpen((v) => !v)
              }
            >
              <QuietIcon name="panelR" />
            </Button>
          </div>
        </header>
        <AutonomyBanner />
        <AsyncContent
          pending={conversation.isPending}
          error={!data ? conversation.error : null}
          retry={conversation.refetch}
        >
          {data && (
            <>
              <div className="chat-scroll-region relative min-h-0 flex-1 overflow-hidden">
                <div className="chat-header-blur" aria-hidden="true" />
                {messages.length === 0 ? (
                  <ScrollArea
                    className="size-full"
                    viewportProps={{
                      "aria-label": "Conversation start",
                      className: "chat-scroll-viewport",
                    }}
                  >
                    {data.pendingInputRequests.length === 0 ? (
                      <EmptyChatState onPick={pickDraft} />
                    ) : (
                      <div className="mx-auto max-w-[672px] p-4">
                        {data.pendingInputRequests.map((r) => (
                          <QuestionForm key={r.requestId} request={r} />
                        ))}
                      </div>
                    )}
                  </ScrollArea>
                ) : (
                  <MessageScrollerProvider
                    autoScroll
                    defaultScrollPosition="end"
                  >
                    <ScrollOnSend request={sendScrollRequest} />
                    <MessageScroller>
                      <MessageScrollerViewport
                        id="cscroll"
                        aria-label="Main conversation"
                        className="chat-scroll-viewport"
                      >
                        <MessageScrollerContent className="chat-transcript mx-auto">
                          <MessageList
                            messages={messages}
                            lastUserIndex={lastUserIndex}
                            busy={busy}
                            failed={latest?.state === "failed"}
                            onCopyToComposer={pickDraft}
                            onSendAgain={handleSendAgain}
                            layout={layout}
                          />
                          {activeRun && (
                            <MessageScrollerItem messageId="working">
                              <ActiveTurn
                                trace={activeTrace}
                                notes={layout.activeNotes}
                              />
                            </MessageScrollerItem>
                          )}
                          {!activeRun && latest?.state === "failed" && (
                            <MessageScrollerItem messageId="failure">
                              <FailureBubble
                                error={latest.error ?? undefined}
                                onSendAgain={handleSendAgain}
                              />
                            </MessageScrollerItem>
                          )}
                          {data.pendingInputRequests.map((r) => (
                            <MessageScrollerItem
                              key={r.requestId}
                              messageId={r.requestId}
                            >
                              <QuestionForm request={r} />
                            </MessageScrollerItem>
                          ))}
                        </MessageScrollerContent>
                      </MessageScrollerViewport>
                      <MessageScrollerButton aria-label="Scroll to latest" />
                    </MessageScroller>
                  </MessageScrollerProvider>
                )}
              </div>
              <div className="chat-composer mx-auto flex w-full shrink-0 flex-col">
                {conversation.isError && (
                  <Alert role="status">
                    <AlertDescription>
                      Connection interrupted. Reconnecting…
                    </AlertDescription>
                  </Alert>
                )}
                <ErrorNotice
                  error={
                    submit.error ??
                    abort.error ??
                    profiles.error ??
                    config.error ??
                    saveModelChoice.error ??
                    (latest?.state === "failed" &&
                    latest.error &&
                    !messages.length
                      ? new Error(latest.error)
                      : null)
                  }
                />
                <InputGroup ref={composerRef}>
                  {selectedSkills.length > 0 && (
                    <div
                      className="flex flex-wrap gap-1 px-2 pt-1"
                      role="list"
                      aria-label="Selected skills"
                    >
                      {selectedSkills.map((name) => (
                        <span
                          key={name}
                          className="inline-flex max-w-full items-center gap-1 rounded-md bg-secondary px-2 py-1 text-xs text-secondary-foreground"
                          role="listitem"
                        >
                          <span className="truncate">{name}</span>
                          <Button
                            variant="ghost"
                            size="icon-xs"
                            aria-label={`Remove skill ${name}`}
                            disabled={submit.isPending}
                            onClick={() => removeSkill(name)}
                          >
                            <QuietIcon name="close" size={12} />
                          </Button>
                        </span>
                      ))}
                    </div>
                  )}
                  <InputGroupTextarea
                    className="max-h-40 overflow-y-auto"
                    ref={textareaRef}
                    aria-label="Message RushDino"
                    placeholder="Message RushDino…"
                    value={draft}
                    onChange={(e) => {
                      const value = e.target.value;
                      const cursor = e.target.selectionStart;
                      setDraft(value);
                      const match = /(?:^|\s)\/([^\s/]*)$/.exec(
                        value.slice(0, cursor),
                      );
                      const query = match?.[1];
                      if (query !== undefined && !submit.isPending) {
                        skillCommandRange.current = {
                          start: cursor - query.length - 1,
                          end: cursor,
                        };
                        setSkillSearch(query);
                        setSkillPickerOpen(true);
                      } else {
                        skillCommandRange.current = null;
                        setSkillPickerOpen(false);
                      }
                    }}
                    aria-expanded={skillPickerOpen}
                    role={skillPickerOpen ? "combobox" : undefined}
                    aria-autocomplete={skillPickerOpen ? "list" : undefined}
                    rows={1}
                    maxLength={100000}
                    onKeyDown={(e) => {
                      const cursor = e.currentTarget.selectionStart;
                      const atCommandBoundary =
                        cursor === e.currentTarget.selectionEnd &&
                        (cursor === 0 ||
                          /\s/.test(e.currentTarget.value.charAt(cursor - 1)));
                      if (
                        e.key === "/" &&
                        !e.ctrlKey &&
                        !e.metaKey &&
                        !e.altKey &&
                        !e.nativeEvent.isComposing &&
                        !submit.isPending &&
                        atCommandBoundary
                      ) {
                        e.preventDefault();
                        changeSkillPickerOpen(true);
                        return;
                      }
                      if (skillPickerOpen) {
                        if (e.key === "Enter") e.preventDefault();
                        if (e.key === "Escape") {
                          e.preventDefault();
                          changeSkillPickerOpen(false);
                          requestAnimationFrame(() =>
                            textareaRef.current?.focus(),
                          );
                        }
                        return;
                      }
                      if (
                        e.key === "Enter" &&
                        !e.shiftKey &&
                        !e.nativeEvent.isComposing
                      ) {
                        e.preventDefault();
                        void handleSend();
                      }
                    }}
                  />
                  <InputGroupAddon align="block-end">
                    <SkillPicker
                      open={skillPickerOpen}
                      onOpenChange={changeSkillPickerOpen}
                      selectedNames={selectedSkills}
                      onSelectSkill={addSkill}
                      query={skillSearch}
                      textareaRef={textareaRef}
                      composerRef={composerRef}
                      disabled={submit.isPending}
                    />
                    <Popover
                      open={modelPickerOpen}
                      onOpenChange={(open) => changeModelPickerOpen(open)}
                    >
                      <PopoverTrigger
                        render={
                          <InputGroupButton
                            ref={modelTriggerRef}
                            disabled={
                              config.isPending ||
                              config.isError ||
                              saveModelChoice.isPending
                            }
                            className="chat-model ml-auto rounded-full text-xs"
                            aria-label={
                              activeModelName
                                ? `Model: ${activeModelName}`
                                : "Choose a model or connect a provider"
                            }
                          />
                        }
                      >
                        <QuietIcon name="chip" data-icon="inline-start" />
                        <span className="max-w-40 truncate">
                          {(activeModelName && autoModel
                            ? "Auto (Jev)"
                            : activeModelName) ||
                            (profiles.isPending || config.isPending
                              ? "Loading model…"
                              : "Connect a provider")}
                        </span>
                        <QuietIcon name="chevD" data-icon="inline-end" />
                      </PopoverTrigger>
                      <PopoverContent
                        side="top"
                        align="end"
                        className="w-80"
                        id="model-picker"
                      >
                        <PopoverTitle>Model for this chat</PopoverTitle>
                        {profiles.isPending ? (
                          <p role="status">Loading provider profiles…</p>
                        ) : profiles.isError ? (
                          <>
                            <ErrorNotice error={profiles.error} />
                            <Button
                              variant="outline"
                              onClick={() => void profiles.refetch()}
                            >
                              Retry loading profiles
                            </Button>
                          </>
                        ) : activeProfile ? (
                          <FieldGroup>
                            <Field>
                              <FieldLabel htmlFor="chat-profile">
                                Provider profile
                              </FieldLabel>
                              <NativeSelect
                                id="chat-profile"
                                disabled={
                                  saveModelChoice.isPending ||
                                  config.isPending ||
                                  config.isError
                                }
                                className="w-full"
                                value={activeProfile.id}
                                onChange={(e) => {
                                  selectModelChoice({
                                    profileId: e.target.value,
                                    model: null,
                                  });
                                }}
                              >
                                {profiles.data?.map((p) => (
                                  <NativeSelectOption key={p.id} value={p.id}>
                                    {p.name}
                                  </NativeSelectOption>
                                ))}
                              </NativeSelect>
                            </Field>
                            <Field>
                              <FieldLabel htmlFor="chat-model">
                                Model
                              </FieldLabel>
                              <NativeSelect
                                id="chat-model"
                                className="w-full"
                                disabled={
                                  saveModelChoice.isPending ||
                                  config.isPending ||
                                  config.isError
                                }
                                value={activeModelName}
                                onChange={(e) =>
                                  selectModelChoice({
                                    profileId: activeProfile.id,
                                    model: e.target.value,
                                  })
                                }
                              >
                                {modelOptions.map((option) => (
                                  <NativeSelectOption
                                    key={option.id}
                                    value={option.id}
                                  >
                                    {option.name || option.id}
                                    {option.is_free ? " · Free" : ""}
                                  </NativeSelectOption>
                                ))}
                              </NativeSelect>
                              <FieldDescription>
                                {models.isFetching
                                  ? "Loading models…"
                                  : saveModelChoice.isPending
                                    ? "Saving to server…"
                                    : model === null
                                      ? `Using profile default: ${activeProfile.default_model || "not set"}`
                                      : "Saved on the server."}
                              </FieldDescription>
                              {models.isError && (
                                <>
                                  <ErrorNotice error={models.error} />
                                  <Button
                                    variant="outline"
                                    onClick={() => void models.refetch()}
                                  >
                                    Retry loading models
                                  </Button>
                                </>
                              )}
                            </Field>
                            <Button
                              variant="outline"
                              disabled={
                                model === null ||
                                saveModelChoice.isPending ||
                                config.isPending ||
                                config.isError
                              }
                              onClick={() => {
                                selectModelChoice({
                                  profileId: activeProfile.id,
                                  model: null,
                                });
                              }}
                            >
                              Use profile default
                            </Button>
                          </FieldGroup>
                        ) : (
                          <p>No provider profiles are configured.</p>
                        )}
                        <Button
                          variant="ghost"
                          onClick={() => {
                            changeModelPickerOpen(false);
                            navigate("/settings?section=providers");
                          }}
                        >
                          Manage providers…
                        </Button>
                      </PopoverContent>
                    </Popover>
                    <InputGroupButton
                      className="chat-composer-action chat-mic"
                      size="icon-sm"
                      disabled
                      aria-label="Start dictation (unavailable in web)"
                      title="Dictation is not yet available in web"
                    >
                      <QuietIcon name="mic" />
                    </InputGroupButton>
                    {activeRun ? (
                      <InputGroupButton
                        className="chat-send"
                        variant="destructive"
                        size="icon-sm"
                        disabled={abort.isPending}
                        onClick={stopRun}
                        aria-label={
                          abort.isPending ? "Stopping run" : "Stop run"
                        }
                      >
                        {abort.isPending ? (
                          <Spinner />
                        ) : (
                          <QuietIcon name="stop" />
                        )}
                      </InputGroupButton>
                    ) : (
                      <InputGroupButton
                        className="chat-send"
                        variant="default"
                        size="icon-sm"
                        disabled={!canSend}
                        onClick={() => void handleSend()}
                        aria-label={
                          submit.isPending ? "Sending message" : "Send message"
                        }
                      >
                        {submit.isPending ? (
                          <Spinner />
                        ) : (
                          <QuietIcon name="up" />
                        )}
                      </InputGroupButton>
                    )}
                  </InputGroupAddon>
                </InputGroup>
              </div>
            </>
          )}
        </AsyncContent>
      </div>
      <ChatInspector
        open={inspectorVisible}
        isMobile={isMobile}
        conversation={data}
        onClose={closeInspector}
      />
    </div>
  );
}

function ScrollOnSend({ request }: { request: number }) {
  const { scrollToEnd } = useMessageScroller();
  useEffect(() => {
    if (request > 0) scrollToEnd({ behavior: "instant" });
  }, [request, scrollToEnd]);
  return null;
}

function localDateKey(date: Date): string {
  return `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
}

function formatDateSeparator(isoString: string, today: Date): string | null {
  const date = new Date(isoString);
  if (Number.isNaN(date.getTime())) return null;

  const todayKey = localDateKey(today);
  if (localDateKey(date) === todayKey) return "Today";

  const yesterday = new Date(today);
  yesterday.setDate(yesterday.getDate() - 1);
  if (localDateKey(date) === localDateKey(yesterday)) return "Yesterday";

  const options: Intl.DateTimeFormatOptions = { month: "long", day: "numeric" };
  if (date.getFullYear() !== today.getFullYear()) options.year = "numeric";
  return new Intl.DateTimeFormat(undefined, options).format(date);
}

function MessageList({
  messages,
  lastUserIndex,
  busy,
  failed,
  onCopyToComposer,
  onSendAgain,
  layout,
}: {
  messages: Message[];
  lastUserIndex: number;
  busy: boolean;
  failed: boolean;
  onCopyToComposer: (content: string) => void;
  onSendAgain: () => void;
  layout: ReturnType<typeof turnLayout>;
}) {
  const today = new Date();
  let previous: string | null = null;
  return messages.map((message, index) => {
    if (layout.hidden.has(index)) return null;
    const traceId = layout.headers.get(index) ?? null;
    const date = new Date(message.created_at);
    const key = Number.isNaN(date.getTime()) ? null : localDateKey(date);
    const separator =
      key && key !== previous
        ? formatDateSeparator(message.created_at, today)
        : null;
    if (key) previous = key;
    return (
      <Fragment key={message.id}>
        {separator && (
          <MessageScrollerItem messageId={`date-${message.id}`}>
            <Marker className="justify-center text-xs">
              <MarkerContent>{separator}</MarkerContent>
            </Marker>
          </MessageScrollerItem>
        )}
        <MessageScrollerItem messageId={message.id}>
          {message.role === "user" ? (
            <UserTurn
              message={message}
              onCopyToComposer={
                !busy && index === lastUserIndex ? onCopyToComposer : undefined
              }
            />
          ) : (
            <TracedAgentTurn
              message={message}
              traceId={traceId}
              notes={layout.notes.get(index)}
              onSendAgain={
                !busy && !failed && index === messages.length - 1
                  ? onSendAgain
                  : undefined
              }
            />
          )}
        </MessageScrollerItem>
      </Fragment>
    );
  });
}
