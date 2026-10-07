import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { ChevronRight, Folder, Plus } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardTitle,
} from "@/components/ui/card";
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
        subtitle="Persistent workspaces, coordinated by Main with teammates selected by role."
      >
        <Button type="button" onClick={() => setCreating(true)}>
          <Plus data-icon="inline-start" />
          New project
        </Button>
      </PageHeading>
      <AsyncContent
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      >
        {query.data?.items.length ? (
          <Card size="sm" className="gap-0 py-0">
            <CardContent className="p-0">
              <div className="divide-y divide-border">
                {query.data.items.map((p) => (
                  <Link
                    className="group flex min-w-0 items-center gap-3 px-2 py-2.5 outline-none transition-colors hover:bg-muted/50 focus-visible:ring-2 focus-visible:ring-ring"
                    to={`/projects/${encodeURIComponent(p.id)}`}
                    key={p.id}
                  >
                    <Folder
                      aria-hidden="true"
                      className="size-4 shrink-0 text-muted-foreground"
                    />
                    <div className="min-w-0 flex-1">
                      <CardTitle className="truncate text-sm font-medium leading-4">
                        {p.name}
                      </CardTitle>
                      <CardDescription className="mt-0.5 truncate text-xs leading-4">
                        {p.description || p.path || "No description"}
                      </CardDescription>
                    </div>
                    <Badge
                      className="h-5 shrink-0 px-2 text-xs"
                      variant="secondary"
                    >
                      {p.workflowCount} workflows
                    </Badge>
                    <ChevronRight
                      aria-hidden="true"
                      className="size-4 shrink-0 text-muted-foreground"
                    />
                  </Link>
                ))}
              </div>
            </CardContent>
          </Card>
        ) : (
          <EmptyState
            title="A place for your next project"
            description="Create a workspace and Main will assign a persistent project manager."
          >
            <Button type="button" onClick={() => setCreating(true)}>
              Create your first project
            </Button>
          </EmptyState>
        )}
      </AsyncContent>
      {creating ? <ProjectEditor onClose={() => setCreating(false)} /> : null}
    </div>
  );
}
