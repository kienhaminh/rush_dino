import type { ReactNode } from "react";
import { XIcon } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Sheet,
  SheetClose,
  SheetContent,
  SheetDescription,
  SheetTitle,
} from "@/components/ui/sheet";
import { StatusDot } from "@/components/ui/status-dot";
import type { Agent } from "@/features/agents/api";
import type { BotTask } from "./api";
import { AgentLabel, PriorityBars, TaskTime } from "./TaskLabels";
import {
  priorityLabel,
  statusLabel,
  statusTone,
  visibleTaskLabels,
} from "./taskMeta";

/**
 * The task drawer: a read-only 440 px sheet at the right of the Board that
 * follows live bot task updates without exposing internal IDs or manual actions.
 */
export function TaskDrawer({
  task,
  agents,
  onClose,
}: {
  task: BotTask;
  agents: readonly Agent[];
  onClose: () => void;
}) {
  const agentMap = new Map(agents.map((agent) => [agent.id, agent]));
  const labels = visibleTaskLabels(task.labels);

  return (
    <Sheet
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <SheetContent
        side="right"
        size="lg"
        showCloseButton={false}
        className="overflow-hidden"
      >
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="flex h-12 flex-none items-center gap-2 border-b border-hair pr-3 pl-5">
            <span className="mr-auto text-sm text-subtle-foreground">
              Board
            </span>
            <SheetClose
              render={
                <Button
                  variant="ghost"
                  size="icon-sm"
                  aria-label="Close task"
                  title="Close"
                />
              }
            >
              <XIcon />
            </SheetClose>
          </div>

          <ScrollArea className="min-h-0 flex-1">
            <div className="flex flex-col gap-4 px-5 pt-4 pb-5">
              <span
                className={
                  statusTone[task.status] === "done"
                    ? "inline-flex h-6 items-center gap-2 self-start rounded-md bg-success-surface px-2 text-xs font-medium text-success"
                    : "inline-flex h-6 items-center gap-2 self-start rounded-md bg-muted px-2 text-xs font-medium text-muted-foreground"
                }
                data-tone={statusTone[task.status]}
              >
                <StatusDot status={statusTone[task.status]} />
                {statusLabel(task.status)}
              </span>
              <SheetTitle size="lg">{task.title}</SheetTitle>
              <SheetDescription className="sr-only">
                Task details
              </SheetDescription>

              <dl className="grid grid-cols-[112px_minmax(0,1fr)] gap-y-1 text-sm">
                <TaskField label="Assignee">
                  <AgentLabel
                    id={task.assignedAgent}
                    agents={agentMap}
                    size={20}
                  />
                </TaskField>
                <TaskField label="Created by">
                  <AgentLabel
                    id={task.createdBy}
                    agents={agentMap}
                    size={20}
                  />
                </TaskField>
                <TaskField label="Priority">
                  <PriorityBars priority={task.priority} />
                  {priorityLabel(task.priority)}
                </TaskField>
                <TaskField label="Expected proof">
                  <ExpectedProof value={task.expectedProof} />
                </TaskField>
                <TaskField label="Labels">
                  {labels.length > 0 ? (
                    <span className="flex flex-wrap gap-1">
                      {labels.map((label) => (
                        <Badge key={label} variant="outline">
                          {label}
                        </Badge>
                      ))}
                    </span>
                  ) : (
                    <span className="text-subtle-foreground">None</span>
                  )}
                </TaskField>
                <TaskField label="Created">
                  <TaskTime value={task.createdAt} />
                </TaskField>
                <TaskField label="Updated">
                  <TaskTime value={task.updatedAt} />
                </TaskField>
                {task.completedAt ? (
                  <TaskField label="Completed">
                    <TaskTime value={task.completedAt} />
                  </TaskField>
                ) : null}
              </dl>

              <section aria-label="Description">
                <h3 className="mb-1 text-sm font-medium text-subtle-foreground">
                  Description
                </h3>
                {task.description ? (
                  <p className="text-base leading-normal whitespace-pre-wrap break-words">
                    {task.description}
                  </p>
                ) : (
                  <p className="text-base leading-normal text-subtle-foreground">
                    No description.
                  </p>
                )}
              </section>
            </div>
          </ScrollArea>
        </div>
      </SheetContent>
    </Sheet>
  );
}

function TaskField({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  return (
    <div className="contents">
      <dt className="flex min-h-7 items-center text-subtle-foreground">
        {label}
      </dt>
      <dd className="flex min-h-7 min-w-0 items-center gap-2 text-foreground">
        {children}
      </dd>
    </div>
  );
}

function ExpectedProof({ value }: { value?: string | null }) {
  const text = value?.trim();
  if (!text) return <span className="text-subtle-foreground">None</span>;
  if (/^https?:\/\/\S+$/.test(text)) {
    return (
      <a
        className="break-words text-accent-foreground underline decoration-transparent underline-offset-4 hover:decoration-current"
        href={text}
        target="_blank"
        rel="noreferrer noopener"
      >
        {text}
      </a>
    );
  }
  return <span className="break-words">{text}</span>;
}
