import { useQuery } from "@tanstack/react-query";
import { Navigate } from "react-router-dom";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { projectKeys, projectsApi } from "./api";

/** The Projects rail item: opens the first project, the list is beside it. */
export function ProjectsIndex() {
  const projects = useQuery({
    queryKey: projectKeys.all,
    queryFn: ({ signal }) => projectsApi.list(signal),
  });
  const first = projects.data?.items[0];
  if (first)
    return (
      <Navigate to={`/projects/${encodeURIComponent(first.id)}`} replace />
    );
  return (
    <AsyncContent
      pending={projects.isPending}
      error={projects.error}
      retry={projects.refetch}
    >
      <EmptyState
        title="No projects yet"
        description="Create one with + beside Projects in the sidebar."
      />
    </AsyncContent>
  );
}
