import { useIsMobile } from "@/hooks/use-mobile";
import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { useNavigate, useOutletContext } from "react-router-dom";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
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
  InputGroupText,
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
import { ChatMascotHeader } from "./ChatMascotHeader";
import { EmptyChatState } from "./EmptyChatState";
import { AgentTurn, FailureBubble, UserTurn, WorkingBubble } from "./TurnView";
import { QuestionForm } from "./QuestionForm";
import { ChatInspector } from "./ChatInspector";
import { maxSelectedSkills, SkillPicker } from "./SkillPicker";
import type { ChatSkill, Message } from "./api";

const draftKey = "rushdino-web-draft-v1";
type ChatModelChoice = { profileId: string; model: string | null };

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
  const [draft, setDraft] = useState(
    () => sessionStorage.getItem(draftKey) ?? "",
  );
  const [sendScrollRequest, setSendScrollRequest] = useState(0);
  const [modelChoice, setModelChoice] = useState<ChatModelChoice | null>(null);
  const [selectedSkills, setSelectedSkills] = useState<string[]>([]);
  const [skillSearch, setSkillSearch] = useState("");
  const isMobile = useIsMobile(1024);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [mobileInspectorOpen, setMobileInspectorOpen] = useState(false);
  const inspectorVisible = isMobile ? mobileInspectorOpen : inspectorOpen;
  const closeInspector = () =>
    isMobile ? setMobileInspectorOpen(false) : setInspectorOpen(false);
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
  useEffect(() => {
    sessionStorage.setItem(draftKey, draft);
  }, [draft]);
  const messages = useMemo(
    () =>
      data?.messages.filter(
        (m) => ["user", "assistant"].includes(m.role) && m.content,
      ) ?? [],
    [data?.messages],
  );
  const lastUserIndex = messages.map((m) => m.role).lastIndexOf("user");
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
  const metrics = data?.latestMetrics;
  const tokenContext = metrics
    ? `${formatTokenCount(metrics.contextTokens ?? metrics.promptTokens)}${metrics.limitTokens ? ` / ${formatTokenCount(metrics.limitTokens)}` : " tokens"}`
    : null;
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
  const handleRetry = () => {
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
    <div className="flex min-h-0 flex-1">
      <div className="relative flex min-w-0 min-h-0 flex-1 flex-col">
        {messages.length > 0 && <ChatMascotHeader />}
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
            <WorkspaceControls />
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label={
                inspectorVisible ? "Hide Dino settings" : "Show Dino settings"
              }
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
              <div className="relative min-h-0 flex-1 overflow-y-auto">
                <div className="chat-header-blur" aria-hidden="true" />
                {messages.length === 0 ? (
                  data.pendingInputRequests.length === 0 ? (
                    <EmptyChatState onPick={pickDraft} />
                  ) : null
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
                      >
                        <MessageScrollerContent className="chat-transcript mx-auto">
                          <MessageList
                            messages={messages}
                            lastUserIndex={lastUserIndex}
                            busy={busy}
                            failed={latest?.state === "failed"}
                            onEdit={pickDraft}
                            onRetry={handleRetry}
                          />
                          {activeRun &&
                            lastUserIndex === messages.length - 1 && (
                              <MessageScrollerItem messageId="working">
                                <WorkingBubble />
                              </MessageScrollerItem>
                            )}
                          {!activeRun && latest?.state === "failed" && (
                            <MessageScrollerItem messageId="failure">
                              <FailureBubble
                                error={latest.error ?? undefined}
                                onRetry={handleRetry}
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
                {messages.length === 0 &&
                  data.pendingInputRequests.length > 0 && (
                    <div className="mx-auto max-w-3xl p-4">
                      {data.pendingInputRequests.map((r) => (
                        <QuestionForm key={r.requestId} request={r} />
                      ))}
                    </div>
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
                    {tokenContext && (
                      <InputGroupText
                        className="chat-context"
                        aria-label={`Context usage: ${tokenContext}`}
                        title="Reported by the provider for the latest turn"
                      >
                        <span
                          className="chat-context-ring"
                          aria-hidden="true"
                          style={{
                            background: `conic-gradient(var(--muted-foreground) ${metrics?.limitTokens ? Math.min(100, Math.max(0, ((metrics.contextTokens ?? metrics.promptTokens) / metrics.limitTokens) * 100)) : 0}%, var(--border) 0)`,
                          }}
                        />
                        {tokenContext}
                      </InputGroupText>
                    )}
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
                <p
                  className={`chat-hint text-muted-foreground ${draft.trim() || busy ? "" : "invisible"}`}
                >
                  {busy
                    ? "Reply in progress · use Stop to cancel"
                    : "↩ send · ⇧↩ newline"}
                </p>
              </div>
            </>
          )}
        </AsyncContent>
      </div>
      <ChatInspector
        open={inspectorVisible}
        activeProfile={activeProfile}
        activeModel={activeModelName}
        onOpenModelPicker={() => {
          if (isMobile) setMobileInspectorOpen(false);
          changeModelPickerOpen(true);
        }}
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

function formatTokenCount(count: number): string {
  const safeCount = Math.max(0, count);
  return new Intl.NumberFormat(undefined, {
    notation: "compact",
    maximumFractionDigits: 1,
  }).format(safeCount);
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
  onEdit,
  onRetry,
}: {
  messages: Message[];
  lastUserIndex: number;
  busy: boolean;
  failed: boolean;
  onEdit: (content: string) => void;
  onRetry: () => void;
}) {
  const today = new Date();
  let previous: string | null = null;
  return messages.map((message, index) => {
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
              onEdit={!busy && index === lastUserIndex ? onEdit : undefined}
            />
          ) : (
            <AgentTurn
              message={message}
              onRetry={
                !busy && !failed && index === messages.length - 1
                  ? onRetry
                  : undefined
              }
            />
          )}
        </MessageScrollerItem>
      </Fragment>
    );
  });
}
