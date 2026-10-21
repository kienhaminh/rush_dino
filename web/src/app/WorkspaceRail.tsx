import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import { QuietIcon, type QuietIconName } from "@/components/QuietIcon";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";

export type RailItem = {
  to: string;
  label: string;
  icon: QuietIconName;
  active: boolean;
};

/** One icon in the rail, named by a tooltip on its right. */
function RailButton({
  label,
  hint = label,
  render,
  children,
}: {
  label: string;
  hint?: ReactNode;
  render: React.ReactElement;
  children: ReactNode;
}) {
  return (
    <Tooltip>
      <TooltipTrigger className="workspace-rail-item" render={render}>
        {children}
      </TooltipTrigger>
      <TooltipContent side="right" sideOffset={6}>
        {hint}
      </TooltipContent>
    </Tooltip>
  );
}

/**
 * The always-visible icon rail on desktop. The sidebar belongs to the pages
 * that have one (Projects, Settings): hovering Projects peeks at it, and the
 * toggle pins it open beside the rail.
 */
export function WorkspaceRail({
  open,
  onToggle,
  onPeek,
  onSearch,
  homeActive,
  projectsActive,
  canToggle,
  items,
  settingsActive,
  connection,
}: {
  /** Whether the sidebar is pinned open. */
  open: boolean;
  onToggle: () => void;
  onPeek: (show: boolean) => void;
  onSearch: () => void;
  homeActive: boolean;
  projectsActive: boolean;
  /** False on pages without a sidebar. */
  canToggle: boolean;
  items: RailItem[];
  settingsActive: boolean;
  connection: "connecting" | "connected" | "offline";
}) {
  const peek = (show: boolean) => {
    if (!open) onPeek(show);
  };
  return (
    <nav className="workspace-rail" aria-label="Workspace shortcuts">
      <RailButton
        label={open ? "Hide sidebar" : "Show sidebar"}
        hint={
          <>
            {open ? "Hide sidebar" : "Show sidebar"}
            <kbd data-slot="kbd">⌘B</kbd>
          </>
        }
        render={
          <button
            type="button"
            aria-label={open ? "Hide sidebar" : "Show sidebar"}
            aria-expanded={open}
            disabled={!canToggle}
            onClick={onToggle}
          />
        }
      >
        <QuietIcon name="side" />
      </RailButton>
      <Link
        to="/chat"
        className="workspace-rail-item"
        aria-label="Home"
        aria-current={homeActive ? "page" : undefined}
      >
        <QuietIcon name="home" />
      </Link>
      <RailButton
        label="Projects"
        render={
          <Link
            to="/projects"
            aria-label="Projects"
            aria-current={projectsActive ? "page" : undefined}
            onMouseOver={() => peek(true)}
            onMouseOut={() => peek(false)}
          />
        }
      >
        <QuietIcon name="folder" />
      </RailButton>
      <RailButton
        label="Search workspace"
        hint={
          <>
            Search
            <kbd data-slot="kbd">⌘K</kbd>
          </>
        }
        render={
          <button
            type="button"
            aria-label="Search workspace"
            onClick={onSearch}
          />
        }
      >
        <QuietIcon name="search" />
      </RailButton>
      <span className="workspace-rail-sep" aria-hidden="true" />
      {items.map((item) => (
        <RailButton
          key={item.to}
          label={item.label}
          render={
            <Link
              to={item.to}
              aria-label={item.label}
              aria-current={item.active ? "page" : undefined}
            />
          }
        >
          <QuietIcon name={item.icon} />
        </RailButton>
      ))}
      <RailButton
        label="Settings"
        hint={`Settings · ${connection === "connected" ? "Connected" : connection === "offline" ? "Offline" : "Connecting"}`}
        render={
          <Link
            to="/settings"
            className="mt-auto"
            aria-label="Settings"
            aria-current={settingsActive ? "page" : undefined}
          />
        }
      >
        <QuietIcon name="settings" />
        <span
          className="workspace-rail-status"
          data-connection={connection}
          aria-hidden="true"
        />
      </RailButton>
    </nav>
  );
}
