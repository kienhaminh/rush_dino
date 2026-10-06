import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { ChevronRight, Folder, Plus } from "lucide-react";
import { AsyncContent, EmptyState } from "../../components/AsyncContent";
import { PageHeading } from "../../components/PageHeading";
import { projectsApi, projectKeys } from "./api";
import { ProjectEditor } from "./ProjectEditor";

export function ProjectsPage() {
  const [creating, setCreating] = useState(false);
  const query = useQuery({
    queryKey: projectKeys.all,
    queryFn: ({ signal }) => projectsApi.list(signal),
  });
  return (
    <div className="page">
      <PageHeading
        title="Projects"
        subtitle="Persistent workspaces, each with its own PM and team."
      >
        <button className="primary" onClick={() => setCreating(true)}>
          <Plus size={16} />
          New project
        </button>
      </PageHeading>
      <AsyncContent
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      >
        {query.data?.items.length ? (
          <div className="resource-list">
            {query.data.items.map((p) => (
              <Link
                className="resource-row"
                to={`/projects/${encodeURIComponent(p.id)}`}
                key={p.id}
              >
                <span className="resource-icon">
                  <Folder size={20} />
                </span>
                <div className="resource-description">
                  <strong>{p.name}</strong>
                  <p>{p.description || p.path || "No description"}</p>
                </div>
                <span className="muted">{p.workflowCount} workflows</span>
                <ChevronRight size={16} />
              </Link>
            ))}
          </div>
        ) : (
          <EmptyState
            title="A place for your next project"
            description="Create a workspace and Main will assign a persistent project manager."
          >
            <button onClick={() => setCreating(true)}>
              Create your first project
            </button>
          </EmptyState>
        )}
      </AsyncContent>
      {creating ? <ProjectEditor onClose={() => setCreating(false)} /> : null}
    </div>
  );
}
