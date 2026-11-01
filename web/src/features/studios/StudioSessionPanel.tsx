import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Textarea } from "@/components/ui/textarea";
import { ErrorNotice } from "../../components/AsyncContent";
import { MarkdownContent } from "../chat/MarkdownContent";
import { QuestionForm } from "../chat/QuestionForm";
import type { Conversation } from "../chat/api";
import { projectKeys, projectsApi } from "../projects/api";
import { studioKeys, studiosApi } from "./api";
import type { StudioDetail, StudioSession } from "./api";
import type { BridgeActivity } from "./useStudioBridge";
import "./studios.css";

const roleLabel: Record<string, string> = {
  user: "You",
  assistant: "Agent",
};

/** The chat of the Studio session and the Project it is bound to. */
export function StudioSessionPanel({
  studio,
  projectId,
  onProjectChange,
  session,
  sessionError,
  conversation,
  open,
  activity,
}: {
  studio: StudioDetail;
  projectId: string | null;
  onProjectChange: (projectId: string | null) => void;
  session: StudioSession | undefined;
  sessionError: unknown;
  conversation: Conversation | undefined;
  open: boolean;
  activity: BridgeActivity;
}) {
  const client = useQueryClient();
  const [draft, setDraft] = useState("");
  const projects = useQuery({
    queryKey: projectKeys.all,
    queryFn: ({ signal }) => projectsApi.list(signal),
  });
  const send = useMutation({
    mutationFn: (message: string) =>
      studiosApi.send(studio.id, session!.conversationId, { message }),
    onSuccess: () => {
      setDraft("");
      return client.invalidateQueries({
        queryKey: studioKeys.conversation(session!.conversationId),
      });
    },
  });
  const messages = (conversation?.messages ?? []).filter(
    (message) =>
      (message.role === "user" || message.role === "assistant") &&
      message.content.trim(),
  );
  const questions = conversation?.pendingInputRequests ?? [];
  const submit = () => {
    const message = draft.trim();
    if (message && session && !send.isPending) send.mutate(message);
  };
  return (
    <section className="studio-session" aria-label="Studio session">
      <div className="studio-session-head">
        <label
          className="text-xs text-muted-foreground"
          htmlFor="studio-project"
        >
          Project
        </label>
        <Select
          items={[
            { value: "", label: "No project" },
            ...(projects.data?.items ?? []).map((p) => ({
              value: p.id,
              label: p.name,
            })),
          ]}
          value={projectId ?? ""}
          onValueChange={(value) => onProjectChange(value || null)}
        >
          <SelectTrigger size="sm" id="studio-project" className="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {[
                { value: "", label: "No project" },
                ...(projects.data?.items ?? []).map((p) => ({
                  value: p.id,
                  label: p.name,
                })),
              ].map((option) => (
                <SelectItem key={option.value} value={option.value}>
                  {option.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
        <p className="text-xs text-muted-foreground" aria-live="polite">
          {open
            ? `Agents can see this studio's state${
                studio.actions?.length
                  ? ` and use ${studio.actions.length} action${
                      studio.actions.length === 1 ? "" : "s"
                    }`
                  : ""
              }.`
            : "Open a ready revision to let agents work in it."}
          {activity.actions ? ` ${activity.actions} handled.` : ""}
        </p>
        {activity.error ? (
          <p className="text-xs text-destructive">
            Last studio request failed: {activity.error}
          </p>
        ) : null}
        <ErrorNotice error={sessionError} />
      </div>
      <div className="studio-session-messages">
        <ScrollArea
          className="h-full min-h-0"
          viewportProps={{ "aria-label": "Session messages" }}
        >
          {messages.length || questions.length ? (
            <ol>
              {messages.map((message) => (
                <li data-role={message.role} key={message.id}>
                  <span className="text-xs font-medium text-muted-foreground">
                    {roleLabel[message.role] ?? message.role}
                  </span>
                  {message.role === "assistant" ? (
                    <MarkdownContent content={message.content} />
                  ) : (
                    <p className="whitespace-pre-wrap [overflow-wrap:anywhere]">
                      {message.content}
                    </p>
                  )}
                </li>
              ))}
              {questions.map((request) => (
                <li key={request.requestId}>
                  <QuestionForm
                    conversationKey={studioKeys.conversation(
                      session!.conversationId,
                    )}
                    request={request}
                  />
                </li>
              ))}
            </ol>
          ) : (
            <p className="studio-session-empty">
              Ask an agent to change this studio or work in it with you.
            </p>
          )}
        </ScrollArea>
      </div>
      <form
        className="studio-session-composer"
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <ErrorNotice error={send.error} />
        <Textarea
          aria-label="Message the studio session"
          disabled={!session}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey) {
              event.preventDefault();
              submit();
            }
          }}
          placeholder="Message the agents in this studio"
          rows={2}
          value={draft}
        />
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs text-muted-foreground">
            {conversation?.activeRun ? "Agent is working…" : ""}
          </span>
          <Button
            disabled={!session || !draft.trim() || send.isPending}
            size="sm"
            type="submit"
          >
            Send
          </Button>
        </div>
      </form>
    </section>
  );
}
