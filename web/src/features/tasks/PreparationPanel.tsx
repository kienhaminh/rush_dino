import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Textarea } from "@/components/ui/textarea";
import {
  processKeys,
  processesApi,
  type ProcessDefinition,
} from "../processes/api";
import {
  newTaskCommandId,
  taskKeys,
  tasksApi,
  type PreparationQuestion,
  type TaskCommand,
  type TaskDetail,
  type TaskPreparation,
  type TaskProposal,
} from "./api";

type CommandBody =
  | { action: "answer"; questionId: string; answer?: string; skip?: boolean }
  | { action: "approve"; proposal: TaskProposal };

function useTaskCommand(task: TaskDetail) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (body: CommandBody) => {
      const command: TaskCommand = {
        ...body,
        commandId: newTaskCommandId(),
        expectedVersion: task.version,
      };
      return tasksApi.command(task.id, command);
    },
    onSuccess: (updated) =>
      client.setQueryData(taskKeys.detail(task.id), updated),
    onSettled: () => client.invalidateQueries({ queryKey: taskKeys.all }),
  });
}

function processSteps(process?: ProcessDefinition) {
  return (process?.graph?.nodes ?? [])
    .map((node) => node.id)
    .filter((id) => !id.startsWith("__"))
    .map((id) => id.replaceAll("_", " "));
}

function phaseOneText(
  proposal: TaskProposal,
  processes: ProcessDefinition[] = [],
) {
  const process = processes.find((item) => item.id === proposal.processId);
  if (!process)
    return { name: "Planner chooses", detail: "No Workflow pinned" };
  const steps = processSteps(process);
  return {
    name: process.name,
    detail: [
      process.mode === "fixed" ? "Fixed" : "Adaptive",
      steps.length ? steps.join(", ") : null,
    ]
      .filter(Boolean)
      .join(" · "),
  };
}

function answeredText(questions: PreparationQuestion[]) {
  const answered = questions
    .filter((question) => question.state === "answered")
    .map((question) => question.answer);
  const skipped = questions.filter((question) => question.state === "skipped");
  return [
    answered.length ? `You answered: ${answered.join("; ")}` : null,
    skipped.length
      ? `skipped ${skipped.length === 1 ? "one question" : `${skipped.length} questions`}`
      : null,
  ]
    .filter(Boolean)
    .join("; ");
}

type StepState = "done" | "active" | "waiting" | "pending";

function Step({
  state,
  title,
  note,
  children,
}: {
  state: StepState;
  title: string;
  note?: string;
  children?: React.ReactNode;
}) {
  return (
    <li className="relative space-y-2 border-l pb-4 pl-5 last:border-transparent last:pb-0">
      <span
        aria-hidden="true"
        className={`absolute -left-[5px] top-1.5 size-2.5 rounded-full border-2 ${
          state === "done"
            ? "border-primary bg-primary"
            : state === "waiting"
              ? "border-destructive bg-destructive"
              : state === "active"
                ? "border-primary bg-background"
                : "border-muted-foreground/40 bg-background"
        }`}
      />
      <div className="flex flex-wrap items-center gap-2">
        <h4 className="text-sm font-medium">{title}</h4>
        {state === "waiting" ? (
          <Badge variant="destructive">Needs you</Badge>
        ) : state === "active" ? (
          <Spinner className="size-3" />
        ) : null}
      </div>
      {note ? <p className="text-sm text-muted-foreground">{note}</p> : null}
      {children}
    </li>
  );
}

export function PreparationPanel({ task }: { task: TaskDetail }) {
  const preparation = task.preparation;
  const processes = useQuery({
    queryKey: processKeys.all,
    queryFn: ({ signal }) => processesApi.list(signal),
    enabled: Boolean(preparation?.proposal),
  });
  if (!preparation) return null;
  const sessions = preparation.calls.length;
  const settled = preparation.state === "approved";
  const waiting =
    task.state === "needs_attention" &&
    ["asking", "proposed"].includes(preparation.state);
  return (
    <section className="space-y-4 rounded-lg border bg-card p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="font-semibold">Preparation</h2>
          <p className="text-sm text-muted-foreground">
            Before Phase 1
            {sessions
              ? ` · ${sessions} ${sessions === 1 ? "session" : "sessions"}`
              : ""}
          </p>
        </div>
        {waiting ? (
          <Badge variant="destructive">Needs you</Badge>
        ) : settled ? (
          <Badge variant="secondary">Approved</Badge>
        ) : preparation.state === "cancelled" ? (
          <Badge variant="outline">Cancelled</Badge>
        ) : (
          <Badge>Preparing</Badge>
        )}
      </div>
      {settled ? (
        <p className="text-sm text-muted-foreground">
          Done when approved.{" "}
          {preparation.approved
            ? `${phaseOneText(preparation.approved, processes.data?.items).name} chosen for Phase 1.`
            : null}
        </p>
      ) : (
        <p className="rounded-md bg-muted/60 p-3 text-sm">
          Rex is preparing this task. Nothing runs until you approve what to do.
        </p>
      )}
      <details open={!settled} className="group">
        <summary className="cursor-pointer text-sm font-medium text-muted-foreground group-open:mb-3">
          Steps
        </summary>
        <ol>
          <Step
            state={
              preparation.state !== "reading"
                ? "done"
                : task.state === "planning"
                  ? "active"
                  : "pending"
            }
            title={
              preparation.context.length
                ? `Read ${preparation.context.map((ref) => ref.path).join(", ")}`
                : "Read the idea"
            }
          />
          <ClarifyStep task={task} preparation={preparation} />
          <ProposeStep
            task={task}
            preparation={preparation}
            processes={processes.data?.items ?? []}
          />
        </ol>
      </details>
    </section>
  );
}

function ClarifyStep({
  task,
  preparation,
}: {
  task: TaskDetail;
  preparation: TaskPreparation;
}) {
  const { questions, state } = preparation;
  if (state === "reading")
    return <Step state="pending" title="Clarify the idea" />;
  if (!questions.length)
    return (
      <Step
        state="done"
        title="Clarify the idea"
        note="Rex had no questions."
      />
    );
  if (state !== "asking")
    return (
      <Step
        state="done"
        title="Clarify the idea"
        note={answeredText(questions)}
      />
    );
  const pending = questions.filter((question) => question.state === "pending");
  const index = questions.length - pending.length;
  const current = pending[0];
  return (
    <Step
      state={task.state === "needs_attention" ? "waiting" : "active"}
      title="Clarify the idea"
      note="Rex asked"
    >
      {current ? (
        <QuestionForm
          key={current.id}
          task={task}
          question={current}
          label={`Input requested · ${index + 1} of ${questions.length}`}
        />
      ) : null}
    </Step>
  );
}

function QuestionForm({
  task,
  question,
  label,
}: {
  task: TaskDetail;
  question: PreparationQuestion;
  label: string;
}) {
  const [answer, setAnswer] = useState("");
  const command = useTaskCommand(task);
  const send = (body: { answer?: string; skip?: boolean }) =>
    command.mutate({ action: "answer", questionId: question.id, ...body });
  return (
    <form
      className="space-y-3 rounded-lg border bg-muted/20 p-3"
      onSubmit={(event) => {
        event.preventDefault();
        if (answer.trim()) send({ answer: answer.trim() });
      }}
    >
      <p className="text-xs font-medium text-muted-foreground">{label}</p>
      <p className="text-sm font-medium">{question.prompt}</p>
      {question.options.length ? (
        <div className="flex flex-wrap gap-2" role="group" aria-label="Options">
          {question.options.map((option) => (
            <Button
              key={option}
              type="button"
              size="sm"
              variant={answer === option ? "default" : "outline"}
              aria-pressed={answer === option}
              disabled={command.isPending}
              onClick={() => setAnswer(option)}
            >
              {option}
            </Button>
          ))}
        </div>
      ) : null}
      <Input
        aria-label="Your answer"
        placeholder="Or write your own answer"
        maxLength={1024}
        value={answer}
        disabled={command.isPending}
        onChange={(event) => setAnswer(event.target.value)}
      />
      {command.error ? (
        <p role="alert" className="text-sm text-destructive">
          {command.error.message}
        </p>
      ) : null}
      <div className="flex flex-wrap justify-end gap-2">
        <Button
          type="button"
          variant="ghost"
          size="sm"
          disabled={command.isPending}
          onClick={() => send({ skip: true })}
        >
          Skip, use your best guess
        </Button>
        <Button
          type="submit"
          size="sm"
          disabled={command.isPending || !answer.trim()}
        >
          {command.isPending ? <Spinner data-icon="inline-start" /> : null}
          Answer and resume
        </Button>
      </div>
    </form>
  );
}

function ProposeStep({
  task,
  preparation,
  processes,
}: {
  task: TaskDetail;
  preparation: TaskPreparation;
  processes: ProcessDefinition[];
}) {
  const { state, proposal, approved } = preparation;
  if (state === "approved")
    return <Step state="done" title="Propose the task" note="You approved" />;
  if (state === "proposing")
    return (
      <Step
        state={task.state === "planning" ? "active" : "pending"}
        title="Propose the task"
        note={
          task.state === "planning" ? "Rex is writing the proposal." : undefined
        }
      />
    );
  if (state !== "proposed" || !proposal)
    return <Step state="pending" title="Propose the task" />;
  return (
    <Step
      state={task.state === "needs_attention" ? "waiting" : "active"}
      title="Propose the task"
      note="Rex proposed"
    >
      <ProposalReview
        task={task}
        proposal={approved ?? proposal}
        processes={processes}
      />
    </Step>
  );
}

function ProposalReview({
  task,
  proposal,
  processes,
}: {
  task: TaskDetail;
  proposal: TaskProposal;
  processes: ProcessDefinition[];
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState({
    title: proposal.title,
    request: proposal.request,
    criteria: proposal.criteria.join("\n"),
  });
  const command = useTaskCommand(task);
  const phase = phaseOneText(proposal, processes);
  const edited: TaskProposal = editing
    ? {
        ...proposal,
        title: draft.title.trim(),
        request: draft.request.trim(),
        criteria: draft.criteria
          .split("\n")
          .map((line) => line.trim())
          .filter(Boolean),
      }
    : proposal;
  const valid =
    edited.title &&
    edited.request &&
    edited.criteria.length > 0 &&
    edited.criteria.length <= 32;
  return (
    <section
      aria-label="Proposal to approve"
      className="space-y-3 rounded-lg border bg-muted/20 p-3 text-sm"
    >
      <p className="text-xs font-medium text-muted-foreground">
        Proposal to approve
      </p>
      {editing ? (
        <div className="space-y-3">
          <label className="block space-y-1 font-medium">
            Title
            <Input
              maxLength={128}
              value={draft.title}
              onChange={(event) =>
                setDraft({ ...draft, title: event.target.value })
              }
            />
          </label>
          <label className="block space-y-1 font-medium">
            Request
            <Textarea
              rows={4}
              maxLength={8192}
              value={draft.request}
              onChange={(event) =>
                setDraft({ ...draft, request: event.target.value })
              }
            />
          </label>
          <label className="block space-y-1 font-medium">
            Done when{" "}
            <span className="font-normal text-muted-foreground">
              (one per line)
            </span>
            <Textarea
              rows={4}
              value={draft.criteria}
              onChange={(event) =>
                setDraft({ ...draft, criteria: event.target.value })
              }
            />
          </label>
        </div>
      ) : (
        <>
          <div>
            <h5 className="text-xs font-medium text-muted-foreground">
              Request
            </h5>
            <p className="mt-1 whitespace-pre-wrap">{proposal.request}</p>
          </div>
          <div>
            <h5 className="text-xs font-medium text-muted-foreground">
              Done when
            </h5>
            <DoneWhen criteria={proposal.criteria} />
          </div>
        </>
      )}
      <div>
        <h5 className="text-xs font-medium text-muted-foreground">Phase 1</h5>
        <p className="mt-1">
          <span className="font-medium">{phase.name}</span>{" "}
          <span className="text-muted-foreground">{phase.detail}</span>
        </p>
      </div>
      {proposal.changes ? (
        <p className="text-muted-foreground">
          <span className="font-medium text-foreground">
            Changed from your idea:
          </span>{" "}
          {proposal.changes}
        </p>
      ) : null}
      {command.error ? (
        <p role="alert" className="text-destructive">
          {command.error.message}
        </p>
      ) : null}
      <div className="flex flex-wrap justify-end gap-2">
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={command.isPending}
          onClick={() => setEditing(!editing)}
        >
          {editing ? "Discard edits" : "Edit"}
        </Button>
        <Button
          type="button"
          size="sm"
          disabled={command.isPending || !valid}
          onClick={() =>
            command.mutate({ action: "approve", proposal: edited })
          }
        >
          {command.isPending ? <Spinner data-icon="inline-start" /> : null}
          Approve and start
        </Button>
      </div>
    </section>
  );
}

export function DoneWhen({
  criteria,
  checked,
}: {
  criteria: string[];
  checked?: boolean;
}) {
  return (
    <ul className="mt-1 space-y-1">
      {criteria.map((criterion, index) => (
        <li key={`${index}-${criterion}`} className="flex items-start gap-2">
          <Check
            aria-label={checked ? "Met" : undefined}
            aria-hidden={checked ? undefined : true}
            className={`mt-0.5 size-3.5 shrink-0 ${checked ? "text-primary" : "text-muted-foreground/40"}`}
          />
          <span>{criterion}</span>
        </li>
      ))}
    </ul>
  );
}
