import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useParams } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "../../components/AsyncContent";
import {
  DetailRow,
  DetailSection,
  PageHeading,
} from "../../components/PageHeading";
import { AgentAvatar } from "./AgentAvatar";
import { AgentEditor } from "./AgentEditor";
import { AgentLoopsPanel } from "./AgentLoopsPanel";
import { AgentMoodBadge } from "./AgentMoodBadge";
import { agentsApi, agentKeys, oversightLabel } from "./api";
import type { AgentFile } from "./api";
import { AgentFileEditor } from "./AgentFileEditor";

export function AgentPage() {
  const { id = "" } = useParams();
  const [editing, setEditing] = useState<AgentFile | null>(null);
  const [editingContract, setEditingContract] = useState(false);
  const client = useQueryClient();
  const list = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });
  const runtime = useQuery({
    queryKey: agentKeys.runtime(id),
    queryFn: ({ signal }) => agentsApi.runtime(id, signal),
  });
  const resume = useMutation({
    mutationFn: () => agentsApi.resume(id),
    onSuccess: () => client.invalidateQueries({ queryKey: agentKeys.all }),
  });
  const agent = list.data?.items.find((a) => a.id === id);
  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Agent details",
        className: "page",
        role: "region",
      }}
    >
      <AsyncContent
        pending={list.isPending || runtime.isPending}
        error={list.error ?? runtime.error}
        retry={() => {
          void list.refetch();
          void runtime.refetch();
        }}
      >
        {agent && runtime.data ? (
          <>
            <Button
              variant="link"
              size="sm"
              nativeButton={false}
              render={<Link to="/agents" />}
            >
              ← Agents
            </Button>
            <PageHeading
              title={
                <span className="flex flex-wrap items-center gap-3">
                  <AgentAvatar id={agent.id} name={agent.name} size={56} />
                  <span>{agent.name}</span>
                  <AgentMoodBadge mood={agent.mood} title={agent.activeTask} />
                  {(agent.pendingInboxCount ?? 0) > 0 ? (
                    <Badge variant="attention">
                      {agent.pendingInboxCount} queued
                    </Badge>
                  ) : null}
                </span>
              }
              subtitle={agent.description}
            >
              <div className="flex flex-wrap items-center gap-2">
                {!agent.spaceOwner ? (
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => setEditingContract(true)}
                  >
                    Edit contract
                  </Button>
                ) : null}
                {agent.pausedReason ? (
                  <Button
                    type="button"
                    variant="outline"
                    disabled={resume.isPending}
                    onClick={() => resume.mutate()}
                  >
                    Resume
                  </Button>
                ) : null}
              </div>
            </PageHeading>
            <ErrorNotice error={resume.error} />
            <DetailSection title="Runtime">
              <dl>
                <DetailRow label="Model" value={agent.resolvedModel} />
                <DetailRow label="Tier" value={agent.modelTier} />
                <DetailRow label="Active task" value={agent.activeTask} />
                <DetailRow label="Role" value={agent.teamRole} />
                {agent.spaceOwner ? (
                  <DetailRow label="Space owner" value={agent.spaceOwner} />
                ) : null}
              </dl>
            </DetailSection>
            <DetailSection title="Bot contract">
              <dl>
                <DetailRow label="Rules" value={agent.rules} />
                <DetailRow label="Owns" value={agent.owns} />
                <DetailRow label="Anti-jobs" value={agent.antiJobs} />
                <DetailRow
                  label="Oversight"
                  value={oversightLabel(agent.oversight)}
                />
                <DetailRow
                  label="Proof requirements"
                  value={agent.proofRequirements}
                />
                <DetailRow label="Temperament" value={agent.temperament} />
              </dl>
            </DetailSection>
            <DetailSection title="Recurring loops">
              <AgentLoopsPanel agentId={agent.id} />
            </DetailSection>
            <DetailSection title="Instructions and workspace files">
              <Accordion multiple>
                {runtime.data.files.map((file) => (
                  <AccordionItem value={file.name} key={file.name}>
                    <AccordionTrigger>
                      <span className="flex min-w-0 flex-1 items-center justify-between gap-3">
                        <span className="truncate">{file.name}</span>
                        <Badge variant={file.missing ? "outline" : "secondary"}>
                          {file.missing ? "Missing" : "Available"}
                        </Badge>
                      </span>
                    </AccordionTrigger>
                    <AccordionContent>
                      <div className="flex flex-col items-start gap-3">
                        <pre className="w-full rounded-md bg-muted p-3 font-mono text-xs whitespace-pre-wrap break-words">
                          {file.content || "No content yet."}
                        </pre>
                        {!agent.spaceOwner ? (
                          <Button
                            type="button"
                            variant="outline"
                            size="sm"
                            onClick={() => setEditing(file)}
                          >
                            Edit file
                          </Button>
                        ) : null}
                      </div>
                    </AccordionContent>
                  </AccordionItem>
                ))}
              </Accordion>
            </DetailSection>
            <DetailSection title="Skills">
              {runtime.data.skills.length ? (
                runtime.data.skills.map((skill) => (
                  <div
                    className="flex flex-wrap items-center justify-between gap-3 border-b py-3 last:border-0"
                    key={skill.name}
                  >
                    <strong>{skill.name}</strong>
                    <span className="text-sm text-muted-foreground">
                      {skill.description}
                    </span>
                  </div>
                ))
              ) : (
                <p className="text-sm text-muted-foreground">
                  No assigned skills.
                </p>
              )}
            </DetailSection>
            <DetailSection title="Tools">
              {runtime.data.toolSections.map((section) => (
                <div key={section.id}>
                  <h3 className="mb-2 font-medium">{section.label}</h3>
                  <div className="flex flex-wrap gap-2">
                    {section.tools.map((tool) => (
                      <Badge
                        variant={tool.enabled ? "secondary" : "outline"}
                        key={tool.id}
                        title={tool.description}
                      >
                        {tool.label}
                        {tool.enabled ? "" : " · disabled"}
                      </Badge>
                    ))}
                  </div>
                </div>
              ))}
            </DetailSection>
            {editing ? (
              <AgentFileEditor
                agentId={id}
                file={editing}
                onClose={() => setEditing(null)}
              />
            ) : null}
            {editingContract ? (
              <AgentEditor
                agent={agent}
                onClose={() => setEditingContract(false)}
              />
            ) : null}
          </>
        ) : !agent && list.isSuccess && runtime.isSuccess ? (
          <EmptyState
            title="Bot unavailable"
            description="Its definition may have changed or been removed. Return to Bots to reload available bots."
          >
            <Button
              variant="link"
              nativeButton={false}
              render={<Link to="/agents" />}
            >
              Back to Bots
            </Button>
          </EmptyState>
        ) : null}
      </AsyncContent>
    </ScrollArea>
  );
}
