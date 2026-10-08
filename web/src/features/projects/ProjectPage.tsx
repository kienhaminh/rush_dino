import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  useNavigate,
  useParams,
  useSearchParams,
  Link,
} from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs, TabsList, TabsTrigger, TabsContent } from "@/components/ui/tabs";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import {
  DetailRow,
  DetailSection,
  PageHeading,
} from "../../components/PageHeading";
import { Modal } from "../../components/Modal";
import { projectsApi, projectKeys } from "./api";
import { ProjectEditor } from "./ProjectEditor";
import { ProjectSpecs } from "./ProjectSpecs";
import { ProjectLibrary } from "./ProjectLibrary";

export function ProjectPage() {
  const { id = "" } = useParams();
  const [params, setParams] = useSearchParams();
  const requestedTab = params.get("tab") ?? "overview";
  const tab = ["overview", "workflows", "library", "activity"].includes(
    requestedTab,
  )
    ? requestedTab
    : "overview";
  const openLibrary = (slug?: string) => {
    setParams((previous) => {
      const next = new URLSearchParams(previous);
      next.set("tab", "library");
      if (slug) next.set("spec", slug);
      else next.delete("spec");
      return next;
    });
  };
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
            <Button
              variant="link"
              size="sm"
              nativeButton={false}
              render={<Link to="/projects" />}
            >
              ← Projects
            </Button>
            <PageHeading
              title={project.name}
              subtitle={project.description || "Project workspace"}
            >
              <Button
                type="button"
                variant="outline"
                onClick={() => setEditing(true)}
              >
                Edit project
              </Button>
              <Button
                type="button"
                variant="destructive"
                onClick={() => setDeleting(true)}
              >
                Delete
              </Button>
            </PageHeading>
            <Tabs
              value={tab}
              onValueChange={(value) => {
                setParams((previous) => {
                  const next = new URLSearchParams(previous);
                  next.set("tab", String(value));
                  next.delete("spec");
                  return next;
                });
              }}
            >
              <div className="max-w-full overflow-x-auto pb-2">
                <TabsList variant="line" aria-label="Project sections">
                  <TabsTrigger value="overview">Overview</TabsTrigger>
                  <TabsTrigger value="workflows">Workflows</TabsTrigger>
                  <TabsTrigger value="library">Library</TabsTrigger>
                  <TabsTrigger value="activity">Activity</TabsTrigger>
                </TabsList>
              </div>
              <TabsContent
                value="overview"
                className="flex flex-col gap-5 pt-4"
              >
                <DetailSection title="Overview">
                  <dl>
                    <DetailRow
                      label="Workspace"
                      value={project.path || "Managed by RushDino"}
                    />
                    <DetailRow
                      label="Coordination"
                      value="Main · teammates selected by role"
                    />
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
                      <div
                        className="flex flex-wrap items-center justify-between gap-3 border-b py-3 last:border-0"
                        key={f.id}
                      >
                        <strong>{f.name}</strong>
                        <span className="text-sm text-muted-foreground">
                          {f.path}
                        </span>
                      </div>
                    ))
                  ) : (
                    <p className="text-sm text-muted-foreground">
                      No linked folders.
                    </p>
                  )}
                </DetailSection>
                <ProjectSpecs
                  key={id}
                  projectId={id}
                  compact
                  onOpenLibrary={openLibrary}
                />
              </TabsContent>
              <TabsContent value="library" className="flex flex-col gap-6 pt-4">
                <ProjectSpecs
                  key={id}
                  projectId={id}
                  initialSlug={params.get("spec") ?? undefined}
                  onCloseSpec={() =>
                    setParams(
                      (previous) => {
                        const next = new URLSearchParams(previous);
                        next.delete("spec");
                        return next;
                      },
                      { replace: true },
                    )
                  }
                />
                <ProjectLibrary key={`uploads-${id}`} projectId={id} />
              </TabsContent>
              <TabsContent value="workflows" className="pt-4">
                <DetailSection title="Workflows">
                  {query.data?.workflows.length ? (
                    query.data.workflows.map((w) => (
                      <div
                        className="flex flex-wrap items-center justify-between gap-3 border-b py-3 last:border-0"
                        key={w.workflowId}
                      >
                        <span>{w.objective}</span>
                        <Badge variant="secondary">{w.state}</Badge>
                      </div>
                    ))
                  ) : (
                    <p className="text-sm text-muted-foreground">
                      No workflows yet. Ask Main to organize work for this
                      project.
                    </p>
                  )}
                </DetailSection>
              </TabsContent>
              <TabsContent value="activity" className="pt-4">
                <DetailSection title="Activity">
                  {query.data?.activity.length ? (
                    query.data.activity.map((a) => (
                      <div
                        className="flex flex-wrap items-center justify-between gap-3 border-b py-3 last:border-0"
                        key={a.id}
                      >
                        <span>{a.title}</span>
                        <Badge variant="secondary">{a.state}</Badge>
                      </div>
                    ))
                  ) : (
                    <p className="text-sm text-muted-foreground">
                      No recent activity.
                    </p>
                  )}
                </DetailSection>
              </TabsContent>
            </Tabs>
            <Button nativeButton={false} render={<Link to="/chat" />}>
              Talk to Main
            </Button>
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
                <div className="flex justify-end gap-2">
                  <Button
                    type="button"
                    variant="outline"
                    disabled={remove.isPending}
                    onClick={() => setDeleting(false)}
                  >
                    Cancel
                  </Button>
                  <Button
                    type="button"
                    variant="destructive"
                    disabled={remove.isPending}
                    onClick={() => remove.mutate()}
                  >
                    {remove.isPending ? "Deleting…" : "Delete project"}
                  </Button>
                </div>
              </Modal>
            ) : null}
          </>
        ) : null}
      </AsyncContent>
    </div>
  );
}
