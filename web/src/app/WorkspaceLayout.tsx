import { Suspense, useEffect, useState } from "react";
import { ContentLoading } from "@/components/AsyncContent";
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
  SidebarGroupContent,
  SidebarMenu,
  SidebarMenuItem,
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarInset,
  SidebarTrigger,
  useSidebar,
} from "@/components/ui/sidebar";
import { request } from "../lib/http";
import { learningApi, learningKeys } from "../features/learning/api";
import { spaceKeys, spacesApi } from "../features/spaces/api";
import { MascotAvatar } from "../features/chat/MascotAvatar";
import { QuickNavigation } from "./QuickNavigation";
import { SidebarToggle, WorkspaceRail } from "./WorkspaceRail";
import { useSidebarPeek } from "./useSidebarPeek";
import { WorkspaceControls } from "./WorkspaceControls";
import { PendingSkillReviewNotice } from "./PendingSkillReviewNotice";

/** The title bar names each page with its sidebar icon, as in the mock. */
const pageIcon: Record<string, QuietIconName> = {
  agents: "agents",
  learning: "learning",
  brain: "brain",
  spaces: "spaces",
  settings: "settings",
};

/** Pages whose sidebar lists their own items; the others use the full width. */
const sidebarPages = new Set(["chat", "settings"]);

export function WorkspaceLayout() {
  const location = useLocation();
  const page = (location.pathname.split("/")[1] || "chat").toLowerCase();
  const hasSidebar = sidebarPages.has(page);
  // Whether the reader keeps the sidebar pinned where there is one.
  const [pinned, setPinned] = useState(true);
  return (
    <SidebarProvider
      layout="rail"
      open={hasSidebar && (page === "settings" || pinned)}
      onOpenChange={(open) =>
        hasSidebar && page !== "settings" && setPinned(open)
      }
      style={{ "--sidebar-width": "240px" } as React.CSSProperties}
      className="h-dvh min-h-0 overflow-hidden"
    >
      <WorkspaceShell hasSidebar={hasSidebar} />
    </SidebarProvider>
  );
}
function WorkspaceShell({ hasSidebar }: { hasSidebar: boolean }) {
  const { open, setOpenMobile, toggleSidebar } = useSidebar();
  const [searching, setSearching] = useState(false);
  const location = useLocation();
  const pendingReviews = useQuery({
    queryKey: learningKeys.pendingSkillReviews,
    queryFn: ({ signal }) => learningApi.pendingSkillReviews(signal),
    refetchInterval: 30000,
    retry: false,
  });
  const pendingCount = pendingReviews.data?.proposals.length ?? 0;
  const spacesQuery = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
    refetchInterval: 30000,
    retry: false,
  });
  const spaceScreens = Array.isArray(spacesQuery.data)
    ? spacesQuery.data
        .filter((space) => space.enabled)
        .flatMap((space) => space.screens)
    : [];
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
  const here = location.pathname + location.search;
  const { peeking, hideNow, peek } = useSidebarPeek(open, here);
  const connection = health.isPending
    ? "connecting"
    : health.isSuccess
      ? "connected"
      : "offline";
  const isChat = page === "chat";
  const isSettings = page === "settings";
  const settingsSection =
    new URLSearchParams(location.search).get("section") === "providers"
      ? "providers"
      : new URLSearchParams(location.search).get("section") === "security"
        ? "security"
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
    count = 0,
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
      {count > 0 ? (
        <SidebarMenuBadge aria-label={`${count} pending skill reviews`}>
          {count}
        </SidebarMenuBadge>
      ) : null}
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
        onPeek={(show) => hasSidebar && peek(show)}
        onSearch={() => setSearching(true)}
        homeActive={isChat}
        items={[
          {
            to: "/agents",
            label: "Agents",
            icon: "agents",
            active: page === "agents",
          },
          {
            to: "/learning",
            label: "Learning",
            icon: "learning",
            active: page === "learning",
            count: pendingCount,
          },
          {
            to: "/brain",
            label: "Brain",
            icon: "brain",
            active: page === "brain",
          },
          {
            to: "/spaces",
            label: "Spaces",
            icon: "spaces",
            active: location.pathname === "/spaces",
          },
          ...spaceScreens.map((screen) => ({
            to: screen.route,
            label: screen.label,
            icon: (screen.icon === "code" ? "code" : "spaces") as QuietIconName,
            active: location.pathname === screen.route,
          })),
        ]}
        settingsActive={isSettings}
        connection={connection}
      />
      {/* The toggle stays put on the header strip whether the sidebar is
          pinned, peeking or hidden; the sidebar header keeps its room. */}
      {hasSidebar && !isSettings && (
        <SidebarToggle open={open} onToggle={toggleSidebar} />
      )}
      <Sidebar
        variant="inset"
        aria-label="Workspace navigation"
        data-peek={peeking ? "" : undefined}
        data-hide-now={hideNow ? "" : undefined}
        onMouseEnter={() => hasSidebar && !open && peek(true)}
        onMouseLeave={() => hasSidebar && !open && peek(false)}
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
              <SidebarGroup spacing="compact">
                <h2 className="flex h-10 items-center px-2 text-xl font-bold text-foreground">
                  Settings
                </h2>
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
                      "/settings?section=security",
                      "Security",
                      <QuietIcon name="securityStandard" />,
                      settingsSection === "security",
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
                  </SidebarMenu>
                </SidebarGroupContent>
              </SidebarGroup>
            </>
          ) : (
            <>
              {/* The rail carries these on desktop; the mobile sheet has no rail. */}
              <SidebarGroup className="mb-2.5 md:hidden">
                <Button
                  variant="outline"
                  className="w-full justify-start"
                  size="default"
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
                </SidebarMenu>
                <SidebarGroupLabel>Workspace</SidebarGroupLabel>
                <SidebarGroupContent>
                  <SidebarMenu>
                    {nav("/agents", "Agents", <QuietIcon name="agents" />)}
                    {nav(
                      "/learning",
                      "Learning",
                      <QuietIcon name="learning" />,
                      page === "learning",
                      pendingCount,
                    )}
                    {nav(
                      "/brain",
                      "Brain",
                      <QuietIcon name="brain" />,
                      page === "brain",
                    )}
                    {nav(
                      "/spaces",
                      "Spaces",
                      <QuietIcon name="spaces" />,
                      location.pathname === "/spaces",
                    )}
                    {spaceScreens.map((screen) =>
                      nav(
                        screen.route,
                        screen.label,
                        <QuietIcon
                          name={screen.icon === "code" ? "code" : "spaces"}
                        />,
                        location.pathname === screen.route,
                      ),
                    )}
                  </SidebarMenu>
                </SidebarGroupContent>
              </SidebarGroup>
              {isChat ? (
                <SidebarGroup>
                  <SidebarGroupLabel>Home</SidebarGroupLabel>
                  <SidebarGroupContent>
                    <SidebarMenu>
                      {nav("/chat", "Main chat", <QuietIcon name="chat" />)}
                    </SidebarMenu>
                  </SidebarGroupContent>
                </SidebarGroup>
              ) : null}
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
          <SidebarTrigger
            aria-label="Toggle sidebar"
            className="md:hidden"
            size="icon"
          />
          {isChat || isSettings ? null : pageIcon[page] ? (
            <QuietIcon
              name={pageIcon[page]}
              className="size-[16px] text-muted-foreground"
            />
          ) : null}
          <span className="shrink-0 text-sm font-semibold">
            {isChat || isSettings
              ? ""
              : location.pathname.startsWith("/spaces/coding")
                ? "Coding"
                : ((
                    {
                      agents: "Agents",
                      learning: "Learning",
                      brain: "Brain",
                      spaces: "Spaces",
                      settings: "Settings",
                    } as Record<string, string>
                  )[page] ?? "RushDino")}
          </span>
          <div
            ref={setActionsSlot}
            className="page-actions ml-auto flex min-w-0 items-center"
          />
          {/* Every page shares these controls; a page may add its own after. */}
          <div className="workspace-toolbar-actions flex items-center">
            {!isSettings && !isChat && <WorkspaceControls />}
            <div ref={setControlsSlot} className="contents" />
          </div>
        </header>
        <div className="workspace-card flex min-h-0 min-w-0 flex-1 flex-col">
          <PendingSkillReviewNotice reviews={pendingReviews.data?.proposals} />
          {/* Keyed by page: a suspended page stays mounted while hidden, and its
            portalled title-bar actions would linger over the next one. */}
          <Suspense key={page} fallback={<ContentLoading />}>
            <PageActionsSlot.Provider
              value={{ actions: actionsSlot, controls: controlsSlot }}
            >
              <Outlet />
            </PageActionsSlot.Provider>
          </Suspense>
        </div>
      </SidebarInset>
      {searching && (
        <QuickNavigation
          onClose={() => {
            setSearching(false);
            setOpenMobile(false);
          }}
        />
      )}
    </>
  );
}
