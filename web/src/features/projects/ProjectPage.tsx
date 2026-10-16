import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  CheckCircle2,
  Clock3,
  Folder,
  LoaderCircle,
} from "lucide-react";
import {
  Link,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router-dom";
import { QuietIcon } from "@/components/QuietIcon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import { Modal } from "../../components/Modal";
import { ProjectWorkflowLink } from "./ProjectWorkflowLink";
import { ProjectEditor } from "./ProjectEditor";
import { ProjectLibrary } from "./ProjectLibrary";
import { ProjectSpecs } from "./ProjectSpecs";
import { projectKeys, projectsApi, type ProjectActivity } from "./api";
import mainMark from "../../../../docs/brand/assets/rushdino-menu-bar.svg?inline";
import "./ProjectPage.css";

const projectTabs = ["overview", "workflows", "library", "activity"] as const;
type ProjectTab = (typeof projectTabs)[number];

function isProjectTab(value: string | null): value is ProjectTab {
  return projectTabs.includes(value as ProjectTab);
}

function readableState(state: string) {
  switch (state) {
    case "queued":
      return "Queued";
    case "executing":
    case "running":
      return "Running";
    case "waiting_for_input":
      return "Waiting for input";
    case "cancelling":
      return "Cancelling";
    case "completed":
      return "Completed";
    case "failed":
      return "Failed";
    case "cancelled":
      return "Cancelled";
    default:
      return state.replaceAll("_", " ");
  }
}

function workflowStateClass(state: string) {
  switch (state) {
    case "queued":
    case "executing":
    case "running":
    case "awaiting_input":
    case "awaiting_approval":
    case "blocked":
    case "waiting_for_input":
    case "cancelling":
      return "project-state-active";
    case "completed":
      return "project-state-completed";
    case "failed":
    case "aborted":
      return "project-state-failed";
    default:
      return "";
  }
}

function workflowStateIcon(state: string) {
  switch (state) {
    case "queued":
      return <Clock3 aria-hidden="true" />;
    case "executing":
    case "running":
    case "cancelling":
      return <LoaderCircle aria-hidden="true" className="animate-spin" />;
    case "waiting_for_input":
    case "awaiting_input":
    case "awaiting_approval":
    case "blocked":
      return <Clock3 aria-hidden="true" />;
    case "completed":
      return <CheckCircle2 aria-hidden="true" />;
    case "failed":
    case "aborted":
      return <AlertCircle aria-hidden="true" />;
    default:
      return null;
  }
}

function ProjectState({ state }: { state: string }) {
  return (
    <Badge
      variant="secondary"
      className={`project-state ${workflowStateClass(state)}`}
    >
      {workflowStateIcon(state)}
      {readableState(state)}
    </Badge>
  );
}

function activityTimestamp(value: string | undefined) {
  if (!value) return null;
  const date = new Date(value);
  if (!Number.isFinite(date.getTime())) return null;
  return new Intl.DateTimeFormat(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(date);
}

function activityDetails(activity: ProjectActivity) {
  const details: string[] = [];
  if (activity.kind) {
    const kind = activity.kind.replaceAll("_", " ");
    details.push(kind.charAt(0).toUpperCase() + kind.slice(1));
  }
  const executions = activity.executions;
  if (executions) {
    if (executions.total === 0) {
      details.push("No commands");
    } else {
      details.push(
        `${executions.total} ${executions.total === 1 ? "command" : "commands"}`,
      );
      if (executions.failed) {
        details.push(`${executions.failed} failed`);
      }
      if (executions.unknown) {
        details.push(`${executions.unknown} outcome unknown`);
      }
      if (executions.cleanupUnconfirmed) {
        details.push(`${executions.cleanupUnconfirmed} cleanup unconfirmed`);
      }
      if (executions.running) {
        details.push(`${executions.running} running`);
      }
    }
  }
  return details.join(" · ");
}

export function ProjectPage() {
  const { id = "" } = useParams();
  const [params, setParams] = useSearchParams();
  const requestedTab = params.get("tab");
  const tab = isProjectTab(requestedTab) ? requestedTab : "overview";
  const [editing, setEditing] = useState(false);
  const [linking, setLinking] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const client = useQueryClient();
  const navigate = useNavigate();
  const query = useQuery({
    queryKey: projectKeys.detail(id),
    queryFn: ({ signal }) => projectsApi.get(id, signal),
    refetchOnMount: "always",
    refetchInterval: 15000,
  });
  const remove = useMutation({
    mutationFn: () => projectsApi.remove(id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: projectKeys.all });
      navigate("/chat");
    },
  });
  const project = query.data?.project;
  const workflows = query.data?.workflows ?? [];
  const activeWorkflows = workflows.filter((workflow) =>
    ["queued", "executing", "waiting_for_input", "cancelling"].includes(
      workflow.state,
    ),
  );
  const completedWorkflows = workflows.filter(
    (workflow) => workflow.state === "completed",
  );
  const failedWorkflows = workflows.filter(
    (workflow) => workflow.state === "failed",
  );
  const overviewWorkflows = (
    activeWorkflows.length ? activeWorkflows : workflows
  ).slice(0, 3);

  const setTab = (nextTab: ProjectTab) => {
    setParams((previous) => {
      const next = new URLSearchParams(previous);
      next.set("tab", nextTab);
      if (nextTab !== "library") next.delete("spec");
      return next;
    });
  };
  const openLibrary = (slug?: string) => {
    setParams((previous) => {
      const next = new URLSearchParams(previous);
      next.set("tab", "library");
      if (slug) next.set("spec", slug);
      else next.delete("spec");
      return next;
    });
  };

  return (
    <div className="page project-page">
      <AsyncContent
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      >
        {project ? (
          <>
            <header className="project-header">
              <span className="project-tile" aria-hidden="true">
                {project.name.trim().charAt(0).toUpperCase() || "#"}
              </span>
              <div className="project-heading">
                <h1>{project.name}</h1>
                <div className="project-meta">
                  <Folder aria-hidden="true" />
                  <span
                    className="project-path"
                    title={project.path || undefined}
                  >
                    {project.path.replace(/^\/Users\/[^/]+(?=\/|$)/, "~") ||
                      "Managed by RushDino"}
                  </span>
                  <span className="project-meta-separator" aria-hidden="true">
                    ·
                  </span>
                  <span className="project-coordination">
                    <span className="project-coordination-icon">
                      <span
                        className="project-main-mark"
                        style={{ maskImage: `url("${mainMark}")` }}
                        aria-hidden="true"
                      />
                    </span>
                    Main · team selected by role
                  </span>
                </div>
              </div>
              <div className="project-toolbar">
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  aria-label="Refresh project"
                  title="Refresh project"
                  disabled={query.isFetching}
                  onClick={() => void query.refetch()}
                >
                  <QuietIcon
                    name="projectRefresh"
                    className={query.isFetching ? "animate-spin" : undefined}
                  />
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  aria-label="Project settings"
                  title="Project settings"
                  onClick={() => setEditing(true)}
                >
                  <QuietIcon name="projectSettings" />
                </Button>
                <Button variant="outline" onClick={() => setLinking(true)}>
                  Link execution
                </Button>
                <Button
                  nativeButton={false}
                  render={<Link to="/chat" />}
                  title="Open the shared conversation with Main"
                >
                  <QuietIcon name="chat" />
                  Talk to Dino
                </Button>
              </div>
            </header>
            {tab === "overview" && project.description ? (
              <p className="project-description">{project.description}</p>
            ) : null}

            <Tabs
              className="project-tabs"
              value={tab}
              onValueChange={(value) => {
                const nextTab = String(value);
                if (isProjectTab(nextTab)) setTab(nextTab);
              }}
            >
              <div className="project-tab-bar">
                <div className="project-tab-scroll">
                  <TabsList variant="default" aria-label="Project sections">
                    <TabsTrigger value="overview">Overview</TabsTrigger>
                    <TabsTrigger value="workflows">
                      Executions
                      <span className="project-tab-count">
                        {workflows.length}
                      </span>
                    </TabsTrigger>
                    <TabsTrigger value="library">Library</TabsTrigger>
                    <TabsTrigger value="activity">Activity</TabsTrigger>
                  </TabsList>
                </div>
              </div>
              <TabsContent value="overview" className="project-tab-content">
                <ScrollArea
                  className="min-h-0 flex-1"
                  viewportProps={{ "aria-label": "Project content" }}
                >
                  <div className="project-overview-grid">
                    <div className="project-overview-main">
                      <div
                        className="project-stats"
                        aria-label="Execution counts"
                      >
                        <div>
                          <span className="project-stat-label">Executions</span>
                          <span className="project-stat-value">
                            {workflows.length}
                          </span>
                        </div>
                        <div>
                          <span className="project-stat-label">Running</span>
                          <span
                            className={`project-stat-value ${activeWorkflows.length ? "project-stat-running" : ""}`}
                          >
                            {activeWorkflows.length}
                          </span>
                        </div>
                        <div>
                          <span className="project-stat-label">Completed</span>
                          <span className="project-stat-value">
                            {completedWorkflows.length}
                          </span>
                        </div>
                        <div>
                          <span className="project-stat-label">Failed</span>
                          <span className="project-stat-value">
                            {failedWorkflows.length}
                          </span>
                        </div>
                      </div>

                      <section className="project-summary-section">
                        <div className="project-section-heading">
                          <h2>Executions</h2>
                          <span className="project-section-count">
                            {workflows.length}
                          </span>
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            className="project-section-action"
                            onClick={() => setTab("workflows")}
                          >
                            View all
                          </Button>
                        </div>
                        {overviewWorkflows.length ? (
                          <div className="project-compact-list">
                            {overviewWorkflows.map((workflow) => (
                              <Link
                                className="project-list-row"
                                key={workflow.workflowId}
                                to={`/workflows/${encodeURIComponent(workflow.workflowId)}`}
                              >
                                <div className="project-row-copy">
                                  <span className="project-row-title">
                                    {workflow.objective}
                                  </span>
                                  <span className="project-row-subtitle">
                                    {workflow.workflowId}
                                  </span>
                                </div>
                                <ProjectState state={workflow.state} />
                              </Link>
                            ))}
                          </div>
                        ) : (
                          <p className="project-empty-inline">
                            No executions yet.
                          </p>
                        )}
                      </section>

                      <section className="project-summary-section project-specs-summary">
                        <ProjectSpecs
                          key={id}
                          projectId={id}
                          onOpenLibrary={openLibrary}
                        />
                      </section>
                    </div>

                    <aside className="project-rail">
                      <section className="project-rail-section">
                        <div className="project-section-heading">
                          <h2>Daily cap</h2>
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            className="project-section-action"
                            onClick={() => setEditing(true)}
                          >
                            Edit
                          </Button>
                        </div>
                        <div className="project-cap-value">
                          {project.dailyUsdCap == null
                            ? "No project override"
                            : `$${project.dailyUsdCap.toFixed(2)} per day`}
                        </div>
                        <p className="project-rail-note">
                          {project.dailyUsdCap == null
                            ? "Uses the global project limit."
                            : "Project spend limit."}
                        </p>
                      </section>

                      <section className="project-rail-section">
                        <div className="project-section-heading">
                          <h2>Folders</h2>
                          {project.folders.length ? (
                            <span className="project-section-count">
                              {project.folders.length}
                            </span>
                          ) : null}
                        </div>
                        {project.folders.length ? (
                          <div className="project-folder-list">
                            {project.folders.map((folder) => (
                              <div
                                className="project-folder-row"
                                key={folder.id}
                              >
                                <Folder aria-hidden="true" />
                                <div className="project-folder-copy">
                                  <span className="project-folder-name">
                                    {folder.name}
                                  </span>
                                  <span
                                    className="project-folder-path"
                                    title={folder.path}
                                  >
                                    {folder.path}
                                  </span>
                                </div>
                              </div>
                            ))}
                          </div>
                        ) : (
                          <p className="project-empty-inline">
                            No linked folders.
                          </p>
                        )}
                      </section>
                    </aside>
                  </div>
                </ScrollArea>
              </TabsContent>
              <TabsContent value="workflows" className="project-tab-content">
                <ScrollArea
                  className="min-h-0 flex-1"
                  viewportProps={{ "aria-label": "Project content" }}
                >
                  <section className="project-detail-list">
                    {workflows.length ? (
                      workflows.map((workflow) => (
                        <Link
                          className="project-list-row"
                          key={workflow.workflowId}
                          to={`/workflows/${encodeURIComponent(workflow.workflowId)}`}
                        >
                          <div className="project-row-copy">
                            <span className="project-row-title">
                              {workflow.objective}
                            </span>
                            <span className="project-row-subtitle">
                              {workflow.workflowId}
                            </span>
                          </div>
                          <ProjectState state={workflow.state} />
                        </Link>
                      ))
                    ) : (
                      <p className="project-empty-inline">
                        No executions yet. Ask Main to plan work for this
                        project.
                      </p>
                    )}
                  </section>
                </ScrollArea>
              </TabsContent>
              <TabsContent value="library" className="project-tab-content">
                <ScrollArea
                  className="min-h-0 flex-1"
                  viewportProps={{ "aria-label": "Project content" }}
                >
                  <ProjectLibrary
                    key={`library-${id}`}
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
                </ScrollArea>
              </TabsContent>
              <TabsContent value="activity" className="project-tab-content">
                <ScrollArea
                  className="min-h-0 flex-1"
                  viewportProps={{ "aria-label": "Project content" }}
                >
                  <section className="project-detail-list">
                    {query.data?.activity.length ? (
                      query.data.activity.map((activity) => (
                        <div className="project-list-row" key={activity.id}>
                          <div className="project-row-copy">
                            <span className="project-row-title">
                              {activity.title}
                            </span>
                            <span className="project-row-subtitle project-activity-details">
                              {[
                                activityTimestamp(activity.createdAt),
                                activityDetails(activity),
                              ]
                                .filter(Boolean)
                                .join(" · ") || readableState(activity.state)}
                            </span>
                          </div>
                          <ProjectState state={activity.state} />
                        </div>
                      ))
                    ) : (
                      <p className="project-empty-inline">
                        No recent activity.
                      </p>
                    )}
                  </section>
                </ScrollArea>
              </TabsContent>
            </Tabs>

            {linking ? (
              <ProjectWorkflowLink
                key={id}
                projectId={id}
                onClose={() => setLinking(false)}
              />
            ) : null}
            {editing ? (
              <ProjectEditor
                project={project}
                onClose={() => setEditing(false)}
                onDelete={() => {
                  setEditing(false);
                  setDeleting(true);
                }}
              />
            ) : null}
            {deleting ? (
              <Modal
                title={`Delete ${project.name}?`}
                busy={remove.isPending}
                onClose={() => setDeleting(false)}
                footer={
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
                }
              >
                <p>Linked executions and files on disk are kept.</p>
                <ErrorNotice error={remove.error} />
              </Modal>
            ) : null}
          </>
        ) : null}
      </AsyncContent>
    </div>
  );
}
