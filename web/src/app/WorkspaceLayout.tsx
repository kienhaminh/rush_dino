import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, Outlet, useLocation } from "react-router-dom";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import {
  Sidebar,
  SidebarProvider,
  SidebarHeader,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupLabel,
  SidebarGroupAction,
  SidebarGroupContent,
  SidebarMenu,
  SidebarMenuItem,
  SidebarMenuButton,
  SidebarInset,
  SidebarTrigger,
  useSidebar,
} from "@/components/ui/sidebar";
import { request } from "../lib/http";
import { projectsApi, projectKeys } from "../features/projects/api";
import { ProjectEditor } from "../features/projects/ProjectEditor";
import { MascotAvatar } from "../features/chat/MascotAvatar";
import { workflowKeys, workflowsApi } from "../features/workflows/api";
import { QuickNavigation } from "./QuickNavigation";
import { AutonomyBanner, WorkspaceControls } from "./WorkspaceControls";

export type WorkspaceContext = {
  sidebarOpen: boolean;
  sidebarCollapsed: boolean;
  toggleSidebar: () => void;
  setSidebarOpen: (open: boolean) => void;
};

export function WorkspaceLayout() {
  return (
    <SidebarProvider
      style={{ "--sidebar-width": "240px" } as React.CSSProperties}
      className="workspace-shell h-dvh min-h-0 overflow-hidden"
    >
      <WorkspaceShell />
    </SidebarProvider>
  );
}
function WorkspaceShell() {
  const { open, openMobile, setOpenMobile, toggleSidebar } = useSidebar();
  const [searching, setSearching] = useState(false);
  const [creating, setCreating] = useState(false);
  const location = useLocation();
  const projects = useQuery({
    queryKey: projectKeys.all,
    queryFn: ({ signal }) => projectsApi.list(signal),
  });
  const health = useQuery({
    queryKey: ["health"],
    queryFn: ({ signal }) =>
      request("/healthz", {
        signal: AbortSignal.any([signal, AbortSignal.timeout(4000)]),
      }),
    refetchInterval: 5000,
    retry: false,
  });
  const page = (location.pathname.split("/")[1] || "chat").toLowerCase();
  const activeProject = projects.data?.items.find(
    (project) =>
      location.pathname === `/projects/${encodeURIComponent(project.id)}`,
  );
  const workflowId =
    page === "workflows" ? location.pathname.split("/")[2] : undefined;
  const workflow = useQuery({
    queryKey: workflowKeys.detail(workflowId ?? ""),
    queryFn: ({ signal }) => workflowsApi.get(workflowId!, signal),
    enabled: Boolean(workflowId),
  });
  const isChat = page === "chat";
  const isSettings = page === "settings";
  const settingsSection =
    new URLSearchParams(location.search).get("section") === "providers"
      ? "providers"
      : "general";
  useEffect(() => {
    const handler = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setSearching((v) => !v);
      }
    };
    document.addEventListener("keydown", handler);
    return () => document.removeEventListener("keydown", handler);
  }, []);
  const nav = (
    to: string,
    label: string,
    icon: React.ReactNode,
    active = location.pathname === to,
  ) => (
    <SidebarMenuItem key={to}>
      <SidebarMenuButton
        isActive={active}
        render={<Link to={to} onClick={() => setOpenMobile(false)} />}
      >
        <>
          {icon}
          <span>{label}</span>
        </>
      </SidebarMenuButton>
    </SidebarMenuItem>
  );
  return (
    <>
      <Sidebar variant="inset" aria-label="Workspace navigation">
        <SidebarHeader>
          <div className="flex items-center justify-between gap-2">
            <Link
              className="flex items-center gap-2"
              to="/chat"
              onClick={() => setOpenMobile(false)}
            >
              <img className="size-[18px]" src="/app-icon.png" alt="" />
              <span className="text-xs font-medium">RushDino</span>
            </Link>
            <SidebarTrigger aria-label="Collapse sidebar" />
          </div>
        </SidebarHeader>
        <SidebarContent>
          {isSettings ? (
            <>
              <SidebarGroup>
                <SidebarMenu>
                  {nav(
                    "/chat",
                    "Back to workspace",
                    <QuietIcon name="back" />,
                    false,
                  )}
                </SidebarMenu>
              </SidebarGroup>
              <SidebarGroup>
                <SidebarGroupLabel>Workspace</SidebarGroupLabel>
                <SidebarGroupContent>
                  <SidebarMenu>
                    {nav(
                      "/settings",
                      "General",
                      <QuietIcon name="settings" />,
                      settingsSection === "general",
                    )}
                  </SidebarMenu>
                </SidebarGroupContent>
              </SidebarGroup>
              <SidebarGroup>
                <SidebarGroupLabel>AI</SidebarGroupLabel>
                <SidebarGroupContent>
                  <SidebarMenu>
                    {nav(
                      "/settings?section=providers",
                      "Providers",
                      <QuietIcon name="chip" />,
                      settingsSection === "providers",
                    )}
                  </SidebarMenu>
                </SidebarGroupContent>
              </SidebarGroup>
            </>
          ) : (
            <>
              <SidebarGroup>
                <Button
                  variant="outline"
                  className="h-[30px] w-full justify-start bg-card/60 text-muted-foreground shadow-none"
                  aria-label="Search workspace"
                  onClick={() => setSearching(true)}
                >
                  <QuietIcon name="search" data-icon="inline-start" />
                  <span>Search</span>
                  <kbd className="ml-auto">⌘ K</kbd>
                </Button>
              </SidebarGroup>
              <SidebarGroup>
                <SidebarMenu>
                  {nav("/chat", "Dino", <MascotAvatar size={20} />)}
                  {nav("/tasks", "Tasks", <QuietIcon name="workflows" />)}
                  {nav(
                    "/workflows",
                    "Workflows",
                    <QuietIcon name="workflows" />,
                    page === "workflows",
                  )}
                </SidebarMenu>
                <SidebarGroupLabel>Workspace</SidebarGroupLabel>
                <SidebarGroupContent>
                  <SidebarMenu>
                    {nav("/agents", "Agents", <QuietIcon name="agents" />)}
                    {nav(
                      "/team-activity",
                      "Team Activity",
                      <QuietIcon name="trace" />,
                    )}
                  </SidebarMenu>
                </SidebarGroupContent>
              </SidebarGroup>
              <SidebarGroup>
                <SidebarGroupLabel>Projects</SidebarGroupLabel>
                <SidebarGroupAction
                  aria-label="New project"
                  onClick={() => setCreating(true)}
                >
                  <QuietIcon name="plus" />
                </SidebarGroupAction>
                <SidebarGroupContent>
                  <SidebarMenu>
                    {projects.data?.items.map((p) =>
                      nav(
                        `/projects/${encodeURIComponent(p.id)}`,
                        p.name,
                        <QuietIcon name="folder" />,
                      ),
                    )}
                  </SidebarMenu>
                  {projects.isError ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => void projects.refetch()}
                    >
                      Unable to load · Retry
                    </Button>
                  ) : projects.data?.items.length === 0 ? (
                    <p className="px-2 text-sm text-muted-foreground">
                      No projects yet
                    </p>
                  ) : null}
                </SidebarGroupContent>
              </SidebarGroup>
            </>
          )}
        </SidebarContent>
        <SidebarFooter>
          <div className="flex items-center gap-2">
            <SidebarMenu className="min-w-0 flex-1">
              {nav(
                "/settings",
                "Settings",
                <QuietIcon name="settings" />,
                isSettings,
              )}
            </SidebarMenu>
            <span
              className="ml-auto flex items-center gap-1.5 whitespace-nowrap text-xs text-muted-foreground"
              role="status"
            >
              <span className="size-1.5 rounded-full bg-emerald-600" />
              {health.isPending
                ? "Connecting"
                : health.isSuccess
                  ? "Connected"
                  : "Offline"}
            </span>
          </div>
        </SidebarFooter>
      </Sidebar>
      <SidebarInset className="min-w-0 overflow-hidden border border-border">
        {!isChat && (
          <header
            className={`quiet-header flex shrink-0 items-center ${activeProject ? "project-window-toolbar" : "border-b"}`}
          >
            <SidebarTrigger
              aria-label="Toggle sidebar"
              className={open ? "md:hidden" : ""}
            />
            {page === "agents" ? (
              <QuietIcon
                name="agents"
                className="size-4 text-muted-foreground"
              />
            ) : page === "workflows" ? (
              <QuietIcon
                name="workflows"
                className="size-4 text-muted-foreground"
              />
            ) : page === "projects" ? (
              <QuietIcon
                name="folder"
                className="size-4 text-muted-foreground"
              />
            ) : null}
            <span className="shrink-0 text-sm font-semibold">
              {activeProject
                ? "Projects"
                : ((
                    {
                      projects: "Projects",
                      workflows: "Workflows",
                      tasks: "Tasks",
                      agents: "Agents",
                      "team-activity": "Team Activity",
                      settings: "Settings",
                    } as Record<string, string>
                  )[page] ?? "RushDino")}
            </span>
            {activeProject ? (
              <>
                <span className="shrink-0 text-muted-foreground">/</span>
                <span className="min-w-0 truncate text-sm font-semibold">
                  {activeProject.name}
                </span>
              </>
            ) : null}
            {workflow.data && workflowId ? (
              <>
                <span className="shrink-0 text-muted-foreground">/</span>
                <span
                  className="min-w-0 truncate text-sm font-semibold"
                  title={workflow.data.objective}
                >
                  {workflow.data.objective}
                </span>
              </>
            ) : null}
            {isSettings && (
              <span className="text-muted-foreground">
                / {settingsSection === "providers" ? "Providers" : "General"}
              </span>
            )}
            <div className="ml-auto flex items-center gap-2">
              {!isSettings && <WorkspaceControls />}
            </div>
          </header>
        )}
        {!isChat && <AutonomyBanner />}
        <Outlet
          context={
            {
              sidebarOpen: openMobile,
              sidebarCollapsed: !open,
              toggleSidebar,
              setSidebarOpen: setOpenMobile,
            } satisfies WorkspaceContext
          }
        />
      </SidebarInset>
      {creating && <ProjectEditor onClose={() => setCreating(false)} />}
      {searching && (
        <QuickNavigation
          projects={projects.data?.items ?? []}
          onClose={() => {
            setSearching(false);
            setOpenMobile(false);
          }}
        />
      )}
    </>
  );
}
