import { Suspense, useEffect, useRef, useState } from "react";
import { ContentLoading } from "@/components/AsyncContent";
import { Skeleton } from "@/components/ui/skeleton";
import { useQuery } from "@tanstack/react-query";
import { Link, Outlet, useLocation } from "react-router-dom";
import { QuietIcon, type QuietIconName } from "@/components/QuietIcon";
import { PageActionsSlot } from "@/components/pageActionsSlot";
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
import { WorkspaceRail } from "./WorkspaceRail";
import { AutonomyBanner, WorkspaceControls } from "./WorkspaceControls";

/** The title bar names each page with its sidebar icon, as in the mock. */
const pageIcon: Record<string, QuietIconName> = {
  agents: "agents",
  workflows: "workflows",
  "team-activity": "trace",
  studios: "studio",
  projects: "folder",
  settings: "settings",
};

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
  const [actionsSlot, setActionsSlot] = useState<HTMLDivElement | null>(null);
  const [controlsSlot, setControlsSlot] = useState<HTMLDivElement | null>(null);
  // Hovering Home peeks at the closed sidebar; a short grace period lets the
  // pointer cross from the rail onto it.
  // Held per address, so following a link closes the peek.
  const here = location.pathname + location.search;
  const [peekAt, setPeekAt] = useState<string | null>(null);
  const peeking = peekAt === here && !open;
  const setPeeking = (show: boolean) => setPeekAt(show ? here : null);
  const peekTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const peek = (show: boolean) => {
    clearTimeout(peekTimer.current);
    if (show) setPeeking(true);
    else peekTimer.current = setTimeout(() => setPeekAt(null), 200);
  };
  useEffect(() => {
    if (!peeking) return;
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape") setPeekAt(null);
    };
    document.addEventListener("keydown", close);
    return () => document.removeEventListener("keydown", close);
  }, [peeking]);
  const connection = health.isPending
    ? "connecting"
    : health.isSuccess
      ? "connected"
      : "offline";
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
      : new URLSearchParams(location.search).get("section") === "metrics"
        ? "metrics"
        : new URLSearchParams(location.search).get("section") === "agents"
          ? "agents"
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
        aria-current={active ? "page" : undefined}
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
      <a
        className="skip-to-content"
        href="#workspace-content"
        onClick={(event) => {
          event.preventDefault();
          document.getElementById("workspace-content")?.focus();
        }}
      >
        Skip to content
      </a>
      <WorkspaceRail
        open={open}
        onToggle={toggleSidebar}
        onPeek={peek}
        onSearch={() => setSearching(true)}
        homeActive={isChat}
        items={[
          {
            to: "/inbox",
            label: "Agent inbox",
            icon: "list",
            active: ["inbox", "tasks", "processes"].includes(page),
          },
          {
            to: "/workflows",
            label: "Workflows",
            icon: "workflows",
            active: page === "workflows",
          },
          {
            to: "/agents",
            label: "Agents",
            icon: "agents",
            active: page === "agents",
          },
          {
            to: "/team-activity",
            label: "Team Activity",
            icon: "trace",
            active: page === "team-activity",
          },
          {
            to: "/studios",
            label: "Studios",
            icon: "studio",
            active: page === "studios",
          },
        ]}
        settingsActive={isSettings}
        connection={connection}
      />
      {/* The brand stays put on the header strip whether the sidebar is
          pinned, peeking or hidden; the sidebar header keeps its room. */}
      <Link className="workspace-brand" to="/chat" aria-label="RushDino home">
        <img className="size-[18px]" src="/app-icon.png" alt="" />
        <span className="workspace-wordmark">RushDino</span>
      </Link>
      <Sidebar
        variant="inset"
        className="workspace-sidebar"
        aria-label="Workspace navigation"
        data-peek={peeking ? "" : undefined}
        onMouseEnter={() => !open && peek(true)}
        onMouseLeave={() => !open && peek(false)}
      >
        <SidebarHeader>
          <div className="flex items-center justify-between gap-2">
            <Link
              className="flex items-center gap-2"
              to="/chat"
              onClick={() => setOpenMobile(false)}
            >
              <img className="size-[18px]" src="/app-icon.png" alt="" />
              <span className="workspace-wordmark">RushDino</span>
            </Link>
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
                    {nav(
                      "/settings?section=metrics",
                      "Metrics",
                      <QuietIcon name="metrics" />,
                      settingsSection === "metrics",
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
                    {nav(
                      "/settings?section=agents",
                      "Coding Agents",
                      <QuietIcon name="term" />,
                      settingsSection === "agents",
                    )}
                  </SidebarMenu>
                </SidebarGroupContent>
              </SidebarGroup>
            </>
          ) : (
            <>
              {/* The rail carries these on desktop; the mobile sheet has no rail. */}
              <SidebarGroup className="workspace-search-group md:hidden">
                <Button
                  variant="outline"
                  className="workspace-search"
                  aria-label="Search workspace"
                  onClick={() => setSearching(true)}
                >
                  <QuietIcon name="search" data-icon="inline-start" />
                  <span>Search</span>
                  <kbd className="ml-auto">⌘K</kbd>
                </Button>
              </SidebarGroup>
              <SidebarGroup className="md:hidden">
                <SidebarMenu>
                  {nav("/chat", "Dino", <MascotAvatar size={20} />)}
                  {nav(
                    "/inbox",
                    "Agent inbox",
                    <QuietIcon name="list" />,
                    ["inbox", "tasks", "processes"].includes(page),
                  )}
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
                    {nav(
                      "/studios",
                      "Studios",
                      <QuietIcon name="studio" />,
                      page === "studios",
                    )}
                  </SidebarMenu>
                </SidebarGroupContent>
              </SidebarGroup>
              <SidebarGroup className="workspace-projects-group">
                <SidebarGroupLabel>
                  Projects
                  <SidebarGroupAction
                    aria-label="New project"
                    onClick={() => setCreating(true)}
                  >
                    <QuietIcon name="plus" />
                  </SidebarGroupAction>
                </SidebarGroupLabel>
                <SidebarGroupContent>
                  <SidebarMenu>
                    {projects.isPending ? (
                      <li
                        className="sidebar-project-loading"
                        aria-label="Loading projects"
                        role="status"
                      >
                        <Skeleton className="h-7 w-full" />
                        <Skeleton className="h-7 w-3/4" />
                      </li>
                    ) : null}
                    {projects.data?.items.map((p) =>
                      nav(
                        `/projects/${encodeURIComponent(p.id)}`,
                        p.name,
                        <span
                          className="sidebar-project-icon"
                          aria-hidden="true"
                        >
                          {Array.from(p.name.trim())[0]?.toUpperCase() || "#"}
                        </span>,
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
                    <Button
                      className="sidebar-create-project"
                      variant="ghost"
                      size="sm"
                      onClick={() => setCreating(true)}
                    >
                      <QuietIcon name="plus" data-icon="inline-start" />
                      Create your first project
                    </Button>
                  ) : null}
                </SidebarGroupContent>
              </SidebarGroup>
            </>
          )}
        </SidebarContent>
        {!isSettings && (
          <SidebarFooter className="md:hidden">
            <SidebarMenu>
              <SidebarMenuItem>
                <SidebarMenuButton
                  aria-label="Settings"
                  render={
                    <Link to="/settings" onClick={() => setOpenMobile(false)} />
                  }
                >
                  <QuietIcon name="settings" />
                  <span>Settings</span>
                  <span
                    className="workspace-connection ml-auto flex shrink-0 items-center whitespace-nowrap font-normal text-muted-foreground"
                    role="status"
                    data-connection={connection}
                  >
                    <span className="size-1.5 rounded-full" />
                    {health.isPending
                      ? "Connecting"
                      : health.isSuccess
                        ? "Connected"
                        : "Offline"}
                  </span>
                </SidebarMenuButton>
              </SidebarMenuItem>
            </SidebarMenu>
          </SidebarFooter>
        )}
      </Sidebar>
      <SidebarInset
        id="workspace-content"
        tabIndex={-1}
        className="min-w-0 overflow-hidden"
      >
        {/* The header sits on the chrome; the page below it is a card. */}
        <header className="quiet-header flex shrink-0 items-center">
          <SidebarTrigger aria-label="Toggle sidebar" className="md:hidden" />
          {page === "inbox" || page === "tasks" || page === "processes" ? (
            <>
              <Link
                to={page === "processes" ? "/inbox" : "/agents"}
                className="shrink-0 text-sm text-muted-foreground hover:text-foreground"
              >
                {page === "processes" ? "Agent inbox" : "Agents"}
              </Link>
              <span className="shrink-0 text-muted-foreground">/</span>
            </>
          ) : isChat ? null : pageIcon[page] ? (
            <QuietIcon
              name={pageIcon[page]}
              className="size-4 text-muted-foreground"
            />
          ) : null}
          <span className="shrink-0 text-sm font-semibold">
            {isChat
              ? ""
              : activeProject
                ? "Projects"
                : ((
                    {
                      projects: "Projects",
                      workflows: "Workflows",
                      inbox: "Agent inbox",
                      tasks: "Agent inbox",
                      processes: "Phase guides",
                      agents: "Agents",
                      "team-activity": "Team Activity",
                      studios: "Studios",
                      settings: "Settings",
                      "ui-kit": "UI kit",
                      scenarios: "Scenarios",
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
            <>
              <span
                className="shrink-0 text-muted-foreground"
                aria-hidden="true"
              >
                /
              </span>
              <span className="shrink-0 text-sm font-semibold">
                {settingsSection === "providers"
                  ? "Providers"
                  : settingsSection === "metrics"
                    ? "Metrics"
                    : settingsSection === "agents"
                      ? "Coding Agents"
                      : "General"}
              </span>
            </>
          )}
          <div
            ref={setActionsSlot}
            className="page-actions ml-auto flex min-w-0 items-center"
          />
          {/* Every page shares these controls; a page may add its own after. */}
          <div className="workspace-toolbar-actions flex items-center">
            {!isSettings && <WorkspaceControls showBackground={!isChat} />}
            <div ref={setControlsSlot} className="contents" />
          </div>
        </header>
        <div className="workspace-card flex min-h-0 min-w-0 flex-1 flex-col">
          <AutonomyBanner />
          {/* Keyed by page: a suspended page stays mounted while hidden, and its
            portalled title-bar actions would linger over the next one. */}
          <Suspense key={page} fallback={<ContentLoading />}>
            <PageActionsSlot.Provider
              value={{ actions: actionsSlot, controls: controlsSlot }}
            >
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
            </PageActionsSlot.Provider>
          </Suspense>
        </div>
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
