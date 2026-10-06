import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, NavLink, Outlet, useLocation } from "react-router-dom";
import {
  Folder,
  MessageCircle,
  PanelLeft,
  Plus,
  RefreshCw,
  Settings,
  Users,
} from "lucide-react";
import { request } from "../lib/http";
import { projectsApi, projectKeys } from "../features/projects/api";
import { ProjectEditor } from "../features/projects/ProjectEditor";
import { AppearanceControl } from "../features/settings/AppearanceControl";

export function WorkspaceLayout() {
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [creating, setCreating] = useState(false);
  const location = useLocation();
  const client = useQueryClient();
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
  const page = location.pathname.split("/")[1] ?? "chat";
  const label =
    (
      {
        chat: "Main",
        projects: "Projects",
        agents: "Agents",
        settings: "Settings",
      } as Record<string, string>
    )[page] ?? "RushDino";
  return (
    <div className={`workspace${sidebarOpen ? " sidebar-open" : ""}`}>
      <aside aria-label="Workspace navigation">
        <Link
          className="brand"
          to="/chat"
          onClick={() => setSidebarOpen(false)}
        >
          <img className="brand-mark" src="/app-icon.png" alt="" />
          <strong>RushDino</strong>
          <span className="local-label">LOCAL</span>
        </Link>
        <nav>
          <NavLink
            className="nav-row"
            to="/chat"
            onClick={() => setSidebarOpen(false)}
          >
            <MessageCircle size={17} />
            Main
          </NavLink>
          <div className="sidebar-heading">Workspace</div>
          <NavLink
            className="nav-row"
            to="/projects"
            onClick={() => setSidebarOpen(false)}
          >
            <Folder size={17} />
            Projects
          </NavLink>
          <NavLink
            className="nav-row"
            to="/agents"
            onClick={() => setSidebarOpen(false)}
          >
            <Users size={17} />
            Agents
          </NavLink>
        </nav>
        <div className="sidebar-heading">
          <span>Projects</span>
          <button
            className="icon-button"
            aria-label="New project"
            onClick={() => setCreating(true)}
          >
            <Plus size={15} />
          </button>
        </div>
        <div className="project-navigation">
          {projects.data?.items.map((project) => (
            <NavLink
              key={project.id}
              className="nav-row"
              to={`/projects/${encodeURIComponent(project.id)}`}
              onClick={() => setSidebarOpen(false)}
            >
              <span className="project-tile">
                {project.name.slice(0, 1).toUpperCase()}
              </span>
              <span className="project-name">{project.name}</span>
            </NavLink>
          ))}
          {projects.isError ? (
            <button
              className="sidebar-empty"
              onClick={() => void projects.refetch()}
            >
              Unable to load · Retry
            </button>
          ) : projects.data?.items.length === 0 ? (
            <p className="sidebar-empty">No projects yet</p>
          ) : null}
        </div>
        <div className="sidebar-footer">
          <NavLink
            className="nav-row"
            to="/settings"
            onClick={() => setSidebarOpen(false)}
          >
            <Settings size={17} />
            Settings
            <span
              className={`connection ${health.isSuccess ? "connected" : "offline"}`}
              role="status"
            >
              {health.isPending
                ? "Connecting"
                : health.isSuccess
                  ? "Connected"
                  : "Offline"}
            </span>
          </NavLink>
        </div>
      </aside>
      {sidebarOpen ? (
        <button
          className="sidebar-backdrop"
          aria-label="Close sidebar"
          onClick={() => setSidebarOpen(false)}
        />
      ) : null}
      <main>
        <header className="toolbar">
          <button
            className="icon-button menu-button"
            aria-label="Toggle sidebar"
            aria-expanded={sidebarOpen}
            onClick={() => setSidebarOpen((open) => !open)}
          >
            <PanelLeft size={18} />
          </button>
          <span>{label}</span>
          <div className="toolbar-actions">
            <button
              className="icon-button"
              aria-label="Refresh workspace"
              onClick={() => void client.invalidateQueries()}
            >
              <RefreshCw size={15} />
            </button>
            <AppearanceControl />
          </div>
        </header>
        <Outlet />
      </main>
      {creating ? <ProjectEditor onClose={() => setCreating(false)} /> : null}
    </div>
  );
}
