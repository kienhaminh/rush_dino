import {
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
  type Ref,
} from "react";
import { useNavigate } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import {
  InputGroup,
  InputGroupTextarea,
  InputGroupAddon,
  InputGroupButton,
} from "@/components/ui/input-group";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";
import { ErrorNotice } from "../../components/AsyncContent";
import { settingsApi, settingsKeys } from "../settings/api";
import type { useChat } from "./useChat";
import { maxSelectedSkills, SkillPicker } from "./SkillPicker";
import { type ChatModelChoice, ModelPicker } from "./ModelPicker";
import type { ChatSkill, Conversation } from "./api";

const draftKey = "rushdino-web-draft-v2";
const legacyDraftKey = "rushdino-web-draft-v1";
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
  send: (text: string, skillNames: string[]) => void;
};

/**
 * The message box with its skill and model pickers. It owns the draft, so
 * typing re-renders only the composer, not the conversation above it.
 */
export function ChatComposer({
  ref,
  chat: { profiles, config, saveModelChoice, submit, abort },
  activeRun,
  connectionLost,
  runError,
  onSend,
}: {
  ref?: Ref<ChatComposerHandle>;
  chat: Pick<
    ReturnType<typeof useChat>,
    "profiles" | "config" | "saveModelChoice" | "submit" | "abort"
  >;
  activeRun: Conversation["activeRun"] | undefined;
  connectionLost: boolean;
  runError: Error | null;
  /** Called as a message goes out, before the server answers. */
  onSend: () => void;
}) {
  const navigate = useNavigate();
  const [savedDraft] = useState(readComposerDraft);
  const [draft, setDraft] = useState(savedDraft.text);
  const [modelChoice, setModelChoice] = useState<ChatModelChoice | null>(null);
  const [selectedSkills, setSelectedSkills] = useState(
    savedDraft.selectedSkills,
  );
  const [skillSearch, setSkillSearch] = useState("");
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
  useEffect(() => {
    saveComposerDraft(draft, selectedSkills);
  }, [draft, selectedSkills]);
  const savedChoice = config.data?.chat_model_choice;
  const choice =
    modelChoice ??
    (savedChoice
      ? { profileId: savedChoice.profile_id, model: savedChoice.model }
      : null);
  // A profile has no model of its own: chat runs only on a chosen model.
  const activeProfile = profiles.data?.find((p) => p.id === choice?.profileId);
  const activeModelName = (activeProfile && choice?.model.trim()) || "";
  const [browsedProfileId, setBrowsedProfileId] = useState<string | null>(null);
  const browsedProfile =
    profiles.data?.find((p) => p.id === browsedProfileId) ??
    activeProfile ??
    profiles.data?.[0];
  // In auto, sending no model lets Jev pick; the picked model is its fallback.
  const autoModel = config.data?.agent?.effective_model_selection === "auto";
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
  function send(text?: string, skillNames?: string[]) {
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
    // The message shows in the conversation at once, so the draft clears now;
    // a send that fails stays there as a failed message with Retry.
    const skills = skillNames ?? selectedSkills;
    if (text === undefined) {
      setDraft("");
      setSelectedSkills([]);
    }
    onSend();
    submit
      .mutateAsync({
        message,
        skillNames: skills,
        profileId: activeProfile.id,
        model: autoModel ? undefined : activeModelName,
      })
      .catch(() => {
        /* The failed message in the conversation shows the error. */
      });
  }
  const models = useQuery({
    queryKey: settingsKeys.models(browsedProfile?.id ?? ""),
    queryFn: ({ signal }) => settingsApi.models(browsedProfile!.id, signal),
    enabled: modelPickerOpen && !!browsedProfile,
    staleTime: 60_000,
  });
  const browsingChosen = !!activeProfile && browsedProfile === activeProfile;
  const modelOptions = [...(models.data ?? [])];
  if (
    browsingChosen &&
    activeModelName &&
    !modelOptions.some((option) => option.id === activeModelName)
  )
    modelOptions.push({ id: activeModelName, name: activeModelName });
  const selectModelChoice = (next: ChatModelChoice) => {
    setModelChoice(next);
    saveModelChoice.mutate(
      { profile_id: next.profileId, model: next.model },
      { onSettled: () => setModelChoice(null) },
    );
  };
  const changeModelPickerOpen = (open: boolean) => {
    setModelPickerOpen(open);
    if (open) setBrowsedProfileId(null);
    if (open && !saveModelChoice.isPending) saveModelChoice.reset();
  };
  const manageProviders = () => {
    changeModelPickerOpen(false);
    navigate("/settings?section=providers");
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
  useImperativeHandle(ref, () => ({
    pickDraft,
    send: (text, skillNames) => send(text, skillNames),
  }));
  return (
    <div className="chat-composer mx-auto flex w-full shrink-0 flex-col">
      {connectionLost && (
        <Alert role="status">
          <AlertDescription>
            Connection interrupted. Reconnecting…
          </AlertDescription>
        </Alert>
      )}
      <ErrorNotice
        error={
          abort.error ??
          profiles.error ??
          config.error ??
          saveModelChoice.error ??
          runError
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
            const match = /(?:^|\s)\/([^\s/]*)$/.exec(value.slice(0, cursor));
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
                      : profiles.data?.length
                        ? "Choose a model"
                        : "Connect a provider"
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
                    : profiles.data?.length
                      ? "Choose a model"
                      : "Connect a provider")}
              </span>
              <QuietIcon name="chevD" data-icon="inline-end" />
            </PopoverTrigger>
            <PopoverContent
              side="top"
              align="end"
              className="w-72 gap-0 p-1"
              id="model-picker"
              aria-label="Model for this chat"
            >
              {profiles.isPending ? (
                <p role="status" className="model-picker-status">
                  <Spinner /> Loading provider profiles…
                </p>
              ) : profiles.isError ? (
                <div className="model-picker-status">
                  <ErrorNotice error={profiles.error} />
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => void profiles.refetch()}
                  >
                    Retry
                  </Button>
                </div>
              ) : browsedProfile ? (
                <ModelPicker
                  key={browsedProfile.id}
                  profiles={profiles.data ?? []}
                  activeProfile={browsedProfile}
                  onBrowse={setBrowsedProfileId}
                  models={modelOptions}
                  model={browsingChosen ? activeModelName : null}
                  loading={models.isFetching}
                  error={models.isError ? models.error : undefined}
                  onRetry={() => void models.refetch()}
                  disabled={
                    saveModelChoice.isPending ||
                    config.isPending ||
                    config.isError
                  }
                  onSelect={selectModelChoice}
                  onManage={manageProviders}
                />
              ) : (
                <div className="model-picker-status">
                  <p>No provider profiles are configured.</p>
                  <Button size="sm" onClick={manageProviders}>
                    Connect a provider
                  </Button>
                </div>
              )}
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
              aria-label={abort.isPending ? "Stopping run" : "Stop run"}
            >
              {abort.isPending ? <Spinner /> : <QuietIcon name="stop" />}
            </InputGroupButton>
          ) : (
            <InputGroupButton
              className="chat-send"
              variant="default"
              size="icon-sm"
              disabled={!canSend}
              onClick={() => send()}
              aria-label={submit.isPending ? "Sending message" : "Send message"}
            >
              {submit.isPending ? <Spinner /> : <QuietIcon name="up" />}
            </InputGroupButton>
          )}
        </InputGroupAddon>
      </InputGroup>
    </div>
  );
}
