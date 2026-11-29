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
  SidebarMenuButton,
  SidebarInset,
  SidebarTrigger,
  useSidebar,
} from "@/components/ui/sidebar";
import { request } from "@/lib/http";
import { useSustainedOffline } from "@/lib/connectionState";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { HomeBotsSidebar } from "../features/home/HomeBotsSidebar";
import { spaceKeys, spacesApi, type SpaceView } from "../features/spaces/api";
import { QuickNavigation } from "./QuickNavigation";
import { type RailItem, WorkspaceRail } from "./WorkspaceRail";

const KNOWN_SPACE_ICONS: ReadonlySet<QuietIconName> = new Set([
  "code",
  "spaces",
  "kanban",
  "folder",
  "book",
  "term",
  "web",
  "file",
  "activity",
  "task",
  "agents",
  "brain",
  "tool",
  "metrics",
  "connector",
  "chat",
  "home",
  "search",
  "palette",
]);

function resolveSpaceIcon(
  icon: string | undefined,
  spaceId: string,
): QuietIconName {
  if (icon && KNOWN_SPACE_ICONS.has(icon as QuietIconName)) {
    return icon as QuietIconName;
  }
  return spaceId === "coding" || spaceId === "build" ? "code" : "spaces";
}

function formatSpaceLabel(id: string): string {
  return id
    .split(/[-_\s]+/)
    .filter(Boolean)
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(" ");
}

function buildInstalledSpaceRailItems(
  spaces: SpaceView[],
  pathname: string,
  selectedSpace: string | null,
): RailItem[] {
  const items: RailItem[] = [];
  for (const space of spaces) {
    if (!space.installed || !space.enabled) {
      continue;
    }
    if (space.screens.length > 0) {
      for (const screen of space.screens) {
        items.push({
          to: screen.route,
          label: screen.label,
          icon: resolveSpaceIcon(screen.icon, space.id),
          active:
            pathname === screen.route ||
            pathname.startsWith(`${screen.route}/`),
        });
      }
    } else {
      items.push({
        to: `/spaces?space=${encodeURIComponent(space.id)}`,
        label: formatSpaceLabel(space.id),
        icon: resolveSpaceIcon(undefined, space.id),
        active: pathname === "/spaces" && selectedSpace === space.id,
      });
    }
  }
  return items;
}

/** The header names the pages that do not draw their own heading. */
const pageTitle: Record<string, string> = {
  "team-activity": "Team Activity",
  brain: "Brain",
  board: "Board",
  channels: "Channels",
  spaces: "Spaces",
  settings: "Settings",
};

/** Pages whose sidebar lists their own items; the others use the full width. */
const sidebarPages = new Set(["chat", "settings"]);

export function WorkspaceLayout() {
  const location = useLocation();
  const page = (location.pathname.split("/")[1] || "chat").toLowerCase();
  // Spaces that draw their own header row, as chat does.
  const fullSpace = ["build", "research", "office"].find(
    (id) =>
      location.pathname === `/spaces/${id}` ||
      location.pathname.startsWith(`/spaces/${id}/`),
  );
  const hasSidebar = sidebarPages.has(page);
  return (
    <SidebarProvider
      layout="rail"
      data-page={fullSpace ?? page}
      open={hasSidebar}
      onOpenChange={() => {}}
      style={
        {
          "--sidebar-width": page === "chat" ? "288px" : "240px",
        } as React.CSSProperties
      }
      className="h-dvh min-h-0 overflow-hidden"
    >
      <WorkspaceShell />
    </SidebarProvider>
  );
}
function WorkspaceShell() {
  const { setOpenMobile } = useSidebar();
  const [searching, setSearching] = useState(false);
  const location = useLocation();
  const health = useQuery({
    queryKey: ["health"],
    queryFn: ({ signal }) =>
      request("/healthz", {
        signal: AbortSignal.any([signal, AbortSignal.timeout(8000)]),
      }),
    refetchInterval: (query) => (query.state.error ? 5000 : 20_000),
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: false,
    retry: 2,
    retryDelay: (attempt) => Math.min(1000 * 2 ** attempt, 4000),
  });
  const healthOffline = useSustainedOffline({
    isError: health.isError,
    isFetching: health.isFetching,
    hasData: health.data !== undefined,
    errorUpdateCount: health.errorUpdateCount,
    dataUpdatedAt: health.dataUpdatedAt,
    threshold: 2,
  });
  const page = (location.pathname.split("/")[1] || "chat").toLowerCase();
  const [leadingSlot, setLeadingSlot] = useState<HTMLDivElement | null>(null);
  const [actionsSlot, setActionsSlot] = useState<HTMLDivElement | null>(null);
  const [controlsSlot, setControlsSlot] = useState<HTMLDivElement | null>(null);
  const connection = health.isPending
    ? "connecting"
    : healthOffline
      ? "offline"
      : "connected";
  const isChat = page === "chat";
  const isSettings = page === "settings";
  const isSpaces = page === "spaces";
  const isBoard = page === "board";
  // A Space's own screen (/spaces/<id>) names itself; /spaces is the list.
  const isSpaceScreen = isSpaces && Boolean(location.pathname.split("/")[2]);
  const hideHeaderTitle = isChat || isSettings || isSpaceScreen;
  const spacesQuery = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
    retry: false,
    staleTime: 10_000,
  });
  const selectedSpace = isSpaces
    ? new URLSearchParams(location.search).get("space")
    : null;
  const installedSpaceItems = buildInstalledSpaceRailItems(
    spacesQuery.data ?? [],
    location.pathname,
    selectedSpace,
  );
  const hasActiveSpaceItem = installedSpaceItems.some((item) => item.active);
  const rawAgentSegment = isChat
    ? location.pathname.slice("/chat".length).replace(/^\/+/, "").split("/")[0]
    : "";
  const activeAgentId = rawAgentSegment
    ? (() => {
        try {
          return decodeURIComponent(rawAgentSegment);
        } catch {
          return rawAgentSegment;
        }
      })()
    : undefined;
  const settingsParams = new URLSearchParams(location.search);
  // Settings sends the old Metrics quota and usage tabs to Providers; the
  // sidebar follows that before the page has loaded and redirected.
  const settingsSection = (():
    "general" | "security" | "metrics" | "providers" => {
    const section = settingsParams.get("section");
    if (
      section === "metrics" &&
      ["quota", "usage"].includes(settingsParams.get("tab") ?? "")
    )
      return "providers";
    return section === "providers" ||
      section === "security" ||
      section === "metrics"
      ? section
      : "general";
  })();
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
        homeActive={isChat}
        brainActive={page === "brain"}
        boardActive={isBoard}
        channelsActive={page === "channels"}
        spacesActive={isSpaces && !hasActiveSpaceItem}
        items={installedSpaceItems}
        settingsActive={isSettings}
        connection={connection}
      />
      <Sidebar variant="inset" aria-label="Workspace navigation">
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
                <h2 className="flex h-10 items-center px-2 text-lg font-medium text-foreground">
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
              {!isChat ? (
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
              ) : null}
              <SidebarGroup className="md:hidden">
                {!isChat ? (
                  <SidebarMenu>
                    {nav("/chat", "Dino", <AgentAvatar id="main" size={20} />)}
                  </SidebarMenu>
                ) : null}
                <SidebarGroupLabel>Workspace</SidebarGroupLabel>
                <SidebarGroupContent>
                  <SidebarMenu>
                    {nav(
                      "/brain",
                      "Brain",
                      <QuietIcon name="brain" />,
                      page === "brain",
                    )}
                    {nav(
                      "/board",
                      "Board",
                      <QuietIcon name="kanban" />,
                      location.pathname === "/board",
                    )}
                    {nav(
                      "/channels",
                      "Channels",
                      <QuietIcon name="channels" />,
                      page === "channels",
                    )}
                    {nav(
                      "/spaces",
                      "Spaces",
                      <QuietIcon name="spaces" />,
                      isSpaces && !hasActiveSpaceItem,
                    )}
                  </SidebarMenu>
                </SidebarGroupContent>
              </SidebarGroup>
              {installedSpaceItems.length > 0 ? (
                <SidebarGroup className="md:hidden">
                  <SidebarGroupLabel>Installed Spaces</SidebarGroupLabel>
                  <SidebarGroupContent>
                    <SidebarMenu>
                      {installedSpaceItems.map((item) =>
                        nav(
                          item.to,
                          item.label,
                          <QuietIcon name={item.icon} />,
                          item.active,
                        ),
                      )}
                    </SidebarMenu>
                  </SidebarGroupContent>
                </SidebarGroup>
              ) : null}
              {isChat ? (
                <HomeBotsSidebar
                  activeAgentId={activeAgentId}
                  onNavigate={() => setOpenMobile(false)}
                  onSearch={() => setSearching(true)}
                />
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
        {/* The header row and the page share the canvas work area. */}
        <header className="quiet-header flex shrink-0 items-center">
          <SidebarTrigger
            aria-label="Toggle sidebar"
            className="md:hidden"
            size="icon"
          />
          <span className="workspace-page-title shrink-0">
            {hideHeaderTitle ? "" : (pageTitle[page] ?? "RushDino")}
          </span>
          <div
            ref={setLeadingSlot}
            className="page-leading flex min-w-0 items-center"
          />
          <div
            ref={setActionsSlot}
            className="page-actions ml-auto flex min-w-0 items-center"
          />
          {/* A page may add its own controls here. */}
          <div className="workspace-toolbar-actions flex items-center">
            <div ref={setControlsSlot} className="contents" />
          </div>
        </header>
        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          {/* Keyed by page: a suspended page stays mounted while hidden, and its
            portalled title-bar actions would linger over the next one. */}
          <Suspense key={page} fallback={<ContentLoading />}>
            <PageActionsSlot.Provider
              value={{
                leading: leadingSlot,
                actions: actionsSlot,
                controls: controlsSlot,
              }}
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
