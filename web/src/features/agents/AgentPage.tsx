import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useParams } from "react-router-dom";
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
import { agentsApi, agentKeys } from "./api";
import type { AgentFile } from "./api";
import { AgentFileEditor } from "./AgentFileEditor";

export function AgentPage() {
  const { id = "" } = useParams();
  const [editing, setEditing] = useState<AgentFile | null>(null);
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
    <div className="page">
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
            <Link className="back-link" to="/agents">
              ← Agents
            </Link>
            <PageHeading
              title={`${agent.emoji} ${agent.name}`}
              subtitle={agent.description}
            >
              <button
                disabled={resume.isPending}
                onClick={() => resume.mutate()}
              >
                Reset auto-pause
              </button>
            </PageHeading>
            <ErrorNotice error={resume.error} />
            <DetailSection title="Runtime">
              <dl>
                <DetailRow label="Model" value={agent.resolvedModel} />
                <DetailRow label="Tier" value={agent.modelTier} />
                <DetailRow label="Project" value={agent.projectName} />
                <DetailRow label="Role" value={agent.teamRole} />
              </dl>
            </DetailSection>
            <DetailSection title="Instructions and workspace files">
              {runtime.data.files.map((file) => (
                <details className="file-item" key={file.name}>
                  <summary>
                    {file.name}
                    <span className="muted">
                      {file.missing ? "Missing" : "Available"}
                    </span>
                  </summary>
                  <pre>{file.content || "No content yet."}</pre>
                  <button onClick={() => setEditing(file)}>Edit file</button>
                </details>
              ))}
            </DetailSection>
            <DetailSection title="Skills">
              {runtime.data.skills.length ? (
                runtime.data.skills.map((skill) => (
                  <div className="list-line" key={skill.name}>
                    <strong>{skill.name}</strong>
                    <span className="muted">{skill.description}</span>
                  </div>
                ))
              ) : (
                <p className="muted">No assigned skills.</p>
              )}
            </DetailSection>
            <DetailSection title="Tools">
              {runtime.data.toolSections.map((section) => (
                <div key={section.id}>
                  <h3>{section.label}</h3>
                  <div className="tool-list">
                    {section.tools.map((tool) => (
                      <span
                        className="status-tag"
                        key={tool.id}
                        title={tool.description}
                      >
                        {tool.label}
                        {tool.enabled ? "" : " · disabled"}
                      </span>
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
          </>
        ) : !agent && list.isSuccess && runtime.isSuccess ? (
          <EmptyState
            title="Agent unavailable"
            description="Its definition may have changed or been removed. Return to the team to reload available agents."
          >
            <Link to="/agents">Back to Agents</Link>
          </EmptyState>
        ) : null}
      </AsyncContent>
    </div>
  );
}
