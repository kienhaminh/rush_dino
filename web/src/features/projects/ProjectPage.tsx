import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useParams, Link } from "react-router-dom";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import {
  DetailRow,
  DetailSection,
  PageHeading,
} from "../../components/PageHeading";
import { Modal } from "../../components/Modal";
import { projectsApi, projectKeys } from "./api";
import { ProjectEditor } from "./ProjectEditor";

export function ProjectPage() {
  const { id = "" } = useParams();
  const [editing, setEditing] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const client = useQueryClient();
  const navigate = useNavigate();
  const query = useQuery({
    queryKey: projectKeys.detail(id),
    queryFn: ({ signal }) => projectsApi.get(id, signal),
    refetchInterval: 15000,
  });
  const remove = useMutation({
    mutationFn: () => projectsApi.remove(id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: projectKeys.all });
      navigate("/projects");
    },
  });
  const project = query.data?.project;
  return (
    <div className="page">
      <AsyncContent
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      >
        {project ? (
          <>
            <Link className="back-link" to="/projects">
              ← Projects
            </Link>
            <PageHeading
              title={project.name}
              subtitle={project.description || "Project workspace"}
            >
              <button onClick={() => setEditing(true)}>Edit project</button>
              <button className="danger" onClick={() => setDeleting(true)}>
                Delete
              </button>
            </PageHeading>
            <DetailSection title="Overview">
              <dl>
                <DetailRow
                  label="Workspace"
                  value={project.path || "Managed by RushDino"}
                />
                <DetailRow label="Project manager" value={project.pmAgentId} />
                <DetailRow label="PM state" value={project.pmState} />
                <DetailRow
                  label="Daily spend cap"
                  value={
                    project.dailyUsdCap == null
                      ? "Global project limit"
                      : `$${project.dailyUsdCap.toFixed(2)}`
                  }
                />
              </dl>
            </DetailSection>
            <DetailSection title="Folders">
              {project.folders.length ? (
                project.folders.map((f) => (
                  <div className="list-line" key={f.id}>
                    <strong>{f.name}</strong>
                    <span className="muted">{f.path}</span>
                  </div>
                ))
              ) : (
                <p className="muted">No linked folders.</p>
              )}
            </DetailSection>
            <DetailSection title="Workflows">
              {query.data?.workflows.length ? (
                query.data.workflows.map((w) => (
                  <div className="list-line" key={w.workflowId}>
                    <span>{w.objective}</span>
                    <span className="status-tag">{w.state}</span>
                  </div>
                ))
              ) : (
                <p className="muted">
                  No workflows yet. Ask Main to organize work for this project.
                </p>
              )}
            </DetailSection>
            <DetailSection title="Activity">
              {query.data?.activity.length ? (
                query.data.activity.map((a) => (
                  <div className="list-line" key={a.id}>
                    <span>{a.title}</span>
                    <span className="status-tag">{a.state}</span>
                  </div>
                ))
              ) : (
                <p className="muted">No recent activity.</p>
              )}
            </DetailSection>
            <Link className="primary button-link" to="/chat">
              Talk to Main
            </Link>
            {editing ? (
              <ProjectEditor
                project={project}
                onClose={() => setEditing(false)}
              />
            ) : null}
            {deleting ? (
              <Modal
                title={`Delete ${project.name}?`}
                busy={remove.isPending}
                onClose={() => setDeleting(false)}
              >
                <p>Linked workflows and files on disk are kept.</p>
                <ErrorNotice error={remove.error} />
                <div className="dialog-actions">
                  <button
                    disabled={remove.isPending}
                    onClick={() => setDeleting(false)}
                  >
                    Cancel
                  </button>
                  <button
                    className="danger"
                    disabled={remove.isPending}
                    onClick={() => remove.mutate()}
                  >
                    {remove.isPending ? "Deleting…" : "Delete project"}
                  </button>
                </div>
              </Modal>
            ) : null}
          </>
        ) : null}
      </AsyncContent>
    </div>
  );
}
