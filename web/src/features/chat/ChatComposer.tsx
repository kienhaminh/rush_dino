import {
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
  type Ref,
} from "react";
import { CircleAlert, WifiOff } from "lucide-react";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import {
  InputGroup,
  InputGroupTextarea,
  InputGroupAddon,
  InputGroupButton,
} from "@/components/ui/input-group";
import { Spinner } from "@/components/ui/spinner";
import { messageOf, request } from "@/lib/http";
import type { useChat } from "./useChat";
import { maxSelectedSkills, SkillPicker } from "./SkillPicker";
import type { ChatSkill, Conversation, Run } from "./api";
import type { OutgoingMessage } from "./outgoingMessage";
import { useDictation } from "./useDictation";
import { DictationWaveform } from "./DictationWaveform";
import { ModelPicker, type ChatModelChoice } from "./ModelPicker";

const draftKey = "rushdino-web-draft-v2";
const legacyDraftKey = "rushdino-web-draft-v1";
const modelChoiceKey = "rushdino-chat-model-choice";
type ComposerDraft = {
  version: 2;
  text: string;
  selectedSkills: string[];
};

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

/** What the page can ask of the composer without holding its state. */
export type ChatComposerHandle = {
  /** Puts text in the composer and focuses it. */
  pickDraft: (text: string) => void;
  /** Sends text with these skills, leaving the draft as it is. */
  send: (
    text: string,
    skillNames: string[],
    steering?: OutgoingMessage["body"]["steering"],
    modelOverride?: Pick<OutgoingMessage["body"], "profileId" | "model">,
  ) => void;
};

/**
 * The message box with its skill picker. It owns the draft, so
 * typing re-renders only the composer, not the conversation above it.
 */
export function ChatComposer({
  ref,
  chat: { profiles, config, submit },
  activeRun,
  connectionLost,
  reconnecting,
  onReconnect,
  awaitingMessage,
  unresolvedSend = false,
  runError,
  onSend,
}: {
  ref?: Ref<ChatComposerHandle>;
  chat: Pick<ReturnType<typeof useChat>, "profiles" | "config" | "submit">;
  activeRun: Conversation["activeRun"] | undefined;
  connectionLost: boolean;
  reconnecting: boolean;
  onReconnect: () => void;
  awaitingMessage: boolean;
  unresolvedSend?: boolean;
  runError: Error | null;
  /** Called as a message goes out, before the server answers. */
  onSend: (
    body: OutgoingMessage["body"],
  ) => ((result: { run: Run } | { error: unknown }) => void) | void;
}) {
  const [savedDraft] = useState(readComposerDraft);
  const [draft, setDraft] = useState(savedDraft.text);
  const [modelChoice, setModelChoice] = useState<ChatModelChoice>(() => {
    try {
      const choice = JSON.parse(localStorage.getItem(modelChoiceKey) ?? "null");
      if (
        choice &&
        typeof choice.profileId === "string" &&
        typeof choice.model === "string" &&
        choice.model.trim()
      )
        return { profileId: choice.profileId, model: choice.model };
    } catch {
      /* Default to Auto when browser storage is unavailable. */
    }
    return null;
  });
  const changeModel = (choice: ChatModelChoice) => {
    setModelChoice(choice);
    try {
      localStorage.setItem(modelChoiceKey, JSON.stringify(choice));
    } catch {
      /* Keep the in-memory choice. */
    }
  };
  const modelUnavailable =
    !!modelChoice &&
    !!profiles.data &&
    !profiles.data.some((profile) => profile.id === modelChoice.profileId);
  const dictationSelection = useRef<{ before: string; after: string } | null>(
    null,
  );
  const dictationCheck = useRef<AbortController | null>(null);
  const [checkingDictation, setCheckingDictation] = useState(false);
  const [dictationErrorDismissed, setDictationErrorDismissed] = useState(false);
  const [dictationError, setDictationError] = useState<string | null>(null);
  const dictation = useDictation((text) => {
    const selection = dictationSelection.current;
    if (selection)
      setDraft(
        selection.before +
          text.slice(
            0,
            Math.max(
              0,
              100000 - selection.before.length - selection.after.length,
            ),
          ) +
          selection.after,
      );
  });
  const dictating = checkingDictation || dictation.phase !== "idle";
  useEffect(() => () => dictationCheck.current?.abort(), []);
  const cancelDictation = () => {
    dictationCheck.current?.abort();
    dictationCheck.current = null;
    setCheckingDictation(false);
    dictationSelection.current = null;
    dictation.cancel();
  };
  const startDictation = async () => {
    if (dictationCheck.current || dictation.phase !== "idle") return;
    setDictationErrorDismissed(false);
    const textarea = textareaRef.current;
    const start = textarea?.selectionStart ?? draft.length;
    const end = textarea?.selectionEnd ?? start;
    dictationSelection.current = {
      before: draft.slice(0, start),
      after: draft.slice(end),
    };
    const controller = new AbortController();
    dictationCheck.current = controller;
    setDictationError(null);
    setCheckingDictation(true);
    try {
      const capability = await request<{
        available: boolean;
        reason: string | null;
      }>("/api/dictation/capabilities", { signal: controller.signal });
      if (controller.signal.aborted) return;
      if (!capability.available) {
        setDictationError(capability.reason || "Dictation is unavailable.");
        return;
      }
      void dictation.start();
    } catch (error) {
      if (!controller.signal.aborted) setDictationError(messageOf(error));
    } finally {
      if (dictationCheck.current === controller) {
        dictationCheck.current = null;
        setCheckingDictation(false);
      }
    }
  };
  const [selectedSkills, setSelectedSkills] = useState(
    savedDraft.selectedSkills,
  );
  const [skillSearch, setSkillSearch] = useState("");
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
  useEffect(() => {
    saveComposerDraft(draft, selectedSkills);
  }, [draft, selectedSkills]);
  const sending = useRef(false);
  const busy =
    submit.isPending ||
    awaitingMessage ||
    !!activeRun?.abortRequested ||
    (!!activeRun &&
      !["running", "awaiting_input", "awaiting_approval"].includes(
        activeRun.state,
      ));
  const canSend =
    !!draft.trim() &&
    !dictating &&
    !connectionLost &&
    !!profiles.data?.length &&
    !profiles.isPending &&
    !config.isPending &&
    !config.isError &&
    (!modelUnavailable || !!activeRun) &&
    !skillPickerOpen &&
    !unresolvedSend &&
    !busy;
  function send(
    text?: string,
    skillNames?: string[],
    steering?: OutgoingMessage["body"]["steering"],
    modelOverride?: Pick<OutgoingMessage["body"], "profileId" | "model">,
  ) {
    const message = (text ?? draft).trim();
    if (
      !message ||
      connectionLost ||
      !profiles.data?.length ||
      profiles.isPending ||
      dictating ||
      busy ||
      sending.current ||
      (text === undefined && unresolvedSend) ||
      config.isPending ||
      config.isError ||
      (modelUnavailable && !activeRun && !modelOverride) ||
      skillPickerOpen
    )
      return;
    const skills = skillNames ?? selectedSkills;
    const body = {
      message,
      skillNames: skills,
      ...(!steering && !activeRun && (modelOverride ?? modelChoice)),
      ...((steering || activeRun) && {
        steering: steering ?? {
          runId: activeRun!.id,
          requestId: crypto.randomUUID(),
        },
      }),
    };
    // Persist the recovery copy before clearing the editable draft.
    const settled = onSend(body);
    if (text === undefined) {
      saveComposerDraft("", []);
      setDraft("");
      setSelectedSkills([]);
    }
    sending.current = true;
    void submit
      .mutateAsync(body)
      .then(
        (run) => settled?.({ run }),
        (error: unknown) => settled?.({ error }),
      )
      .finally(() => {
        sending.current = false;
      });
  }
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
    cancelDictation();
    setDraft(text);
    textareaRef.current?.focus();
  };
  useImperativeHandle(ref, () => ({
    pickDraft,
    send: (text, skillNames, steering, modelOverride) =>
      send(text, skillNames, steering, modelOverride),
  }));
  return (
    <div className="chat-composer mx-auto flex w-full shrink-0 flex-col">
      {connectionLost && (
        <div className="mb-2 flex items-center gap-3 px-2 py-1">
          <WifiOff
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
          <div className="min-w-0 flex-1 text-sm" role="status">
            <p className="font-medium">Chat is temporarily offline</p>
            <p className="text-xs text-muted-foreground">
              You can keep writing. We’ll reconnect automatically.
            </p>
          </div>
          <Button
            variant="ghost"
            size="sm"
            disabled={reconnecting}
            onClick={onReconnect}
          >
            {reconnecting ? (
              <Spinner />
            ) : (
              <QuietIcon name="refresh" size={16} />
            )}
            {reconnecting ? "Connecting…" : "Reconnect"}
          </Button>
        </div>
      )}
      <InputGroup ref={composerRef} variant="composer">
        {modelUnavailable && !activeRun && (
          <p role="alert" className="px-2 pt-2 text-xs text-destructive">
            The selected provider is unavailable. Choose another model or Auto.
          </p>
        )}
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
          readOnly={dictating}
          onChange={(e) => {
            const value = e.target.value;
            const cursor = e.target.selectionStart;
            setDraft(value);
            const match = /(?:^|\s)\/([^\s/]*)$/.exec(value.slice(0, cursor));
            const query = match?.[1];
            if (query !== undefined && !submit.isPending && !activeRun) {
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
              !activeRun &&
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
                requestAnimationFrame(() => textareaRef.current?.focus());
              }
              return;
            }
            if (
              e.key === "Enter" &&
              !e.shiftKey &&
              !e.nativeEvent.isComposing
            ) {
              e.preventDefault();
              send();
            }
          }}
        />
        {runError && (
          <div className="flex items-start gap-2 px-2 pt-1 text-xs text-destructive">
            <CircleAlert className="mt-1 size-3 shrink-0" aria-hidden="true" />
            <p role="alert" className="min-w-0 flex-1 py-1">
              {messageOf(runError)}
            </p>
          </div>
        )}
        {!dictationErrorDismissed && (dictationError || dictation.error) && (
          <div className="flex items-start gap-2 px-2 pt-1 text-xs text-muted-foreground">
            <CircleAlert className="mt-1 size-3 shrink-0" aria-hidden="true" />
            <p role="alert" className="min-w-0 flex-1 py-1">
              {dictationError || dictation.error}
            </p>
            <InputGroupButton
              variant="ghost"
              size="icon-xs"
              aria-label="Dismiss dictation message"
              onClick={() => setDictationErrorDismissed(true)}
            >
              <QuietIcon name="close" size={12} />
            </InputGroupButton>
          </div>
        )}
        <InputGroupAddon align="block-end">
          <SkillPicker
            open={skillPickerOpen}
            onOpenChange={changeSkillPickerOpen}
            selectedNames={selectedSkills}
            onSelectSkill={addSkill}
            query={skillSearch}
            textareaRef={textareaRef}
            composerRef={composerRef}
            disabled={submit.isPending || dictating || !!activeRun}
          />
          {dictating &&
            (dictation.phase === "listening" ? (
              <DictationWaveform stream={dictation.stream} />
            ) : (
              <span
                role="status"
                className="flex min-w-0 flex-1 items-center gap-2 text-xs text-muted-foreground"
              >
                <Spinner className="size-3 shrink-0" />
                <span>
                  {checkingDictation
                    ? "Checking dictation…"
                    : dictation.phase === "connecting"
                      ? "Connecting microphone…"
                      : "Finishing dictation…"}
                </span>
              </span>
            ))}
          <div className="ml-auto flex min-w-0 shrink-0 items-center gap-1.5">
            <ModelPicker
              profiles={profiles.data ?? []}
              choice={modelChoice}
              onChange={changeModel}
              disabled={!!activeRun || busy || dictating || unresolvedSend}
            />
            <InputGroupButton
              size="icon-sm"
              disabled={
                dictation.phase === "finalizing" ||
                (connectionLost && !dictating)
              }
              aria-label={
                dictation.phase === "listening"
                  ? "Stop dictation"
                  : dictating
                    ? "Cancel dictation"
                    : "Start dictation"
              }
              title={
                dictation.phase === "listening"
                  ? "Stop dictation"
                  : dictating
                    ? "Cancel dictation"
                    : "Start dictation"
              }
              onClick={() => {
                if (dictation.phase === "listening") void dictation.stop();
                else if (dictating) cancelDictation();
                else void startDictation();
              }}
            >
              <QuietIcon
                name={dictation.phase === "listening" ? "stop" : "mic"}
              />
            </InputGroupButton>
            <InputGroupButton
              variant="default"
              size="icon-sm"
              disabled={!canSend}
              onClick={() => send()}
              aria-label={
                submit.isPending
                  ? "Sending message"
                  : activeRun
                    ? "Steer Main"
                    : "Send message"
              }
              title={
                activeRun ? "Steer Main at the next safe step" : "Send message"
              }
            >
              <span
                className="chat-state-icon"
                key={submit.isPending ? "sending" : "send"}
              >
                {submit.isPending ? <Spinner /> : <QuietIcon name="up" />}
              </span>
            </InputGroupButton>
          </div>
        </InputGroupAddon>
      </InputGroup>
    </div>
  );
}
