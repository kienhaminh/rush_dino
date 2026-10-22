import type { ReactNode } from "react";
import { CommandIcon } from "lucide-react";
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
 * The always-visible icon rail on desktop, topped by the RushDino logo. The
 * sidebar belongs to the pages that have one (Projects, Settings): hovering
 * Projects peeks at it, and `SidebarToggle` pins it open beside the rail.
 */
export function WorkspaceRail({
  open,
  onPeek,
  onSearch,
  homeActive,
  projectsActive,
  items,
  settingsActive,
  connection,
}: {
  /** Whether the sidebar is pinned open. */
  open: boolean;
  onPeek: (show: boolean) => void;
  onSearch: () => void;
  homeActive: boolean;
  projectsActive: boolean;
  items: RailItem[];
  settingsActive: boolean;
  connection: "connecting" | "connected" | "offline";
}) {
  const peek = (show: boolean) => {
    if (!open) onPeek(show);
  };
  return (
    <nav className="workspace-rail" aria-label="Workspace shortcuts">
      <Link
        to="/chat"
        className="workspace-rail-item workspace-rail-logo"
        aria-label="RushDino home"
      >
        <img src="/app-icon.png" alt="" />
      </Link>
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
            <kbd
              data-slot="kbd"
              className="inline-flex items-center gap-0.5 font-sans text-[11px] leading-none"
              aria-label="Command K"
            >
              <CommandIcon
                className="size-3"
                strokeWidth={1.5}
                aria-hidden="true"
              />
              <span>K</span>
            </kbd>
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

/** Pins the sidebar open or hides it; shown only on pages with a sidebar. */
export function SidebarToggle({
  open,
  onToggle,
}: {
  open: boolean;
  onToggle: () => void;
}) {
  const label = open ? "Hide sidebar" : "Show sidebar";
  return (
    <Tooltip>
      <TooltipTrigger
        className="workspace-rail-item workspace-sidebar-toggle"
        render={
          <button
            type="button"
            aria-label={label}
            aria-expanded={open}
            onClick={onToggle}
          />
        }
      >
        <QuietIcon name="side" />
      </TooltipTrigger>
      <TooltipContent side="bottom" sideOffset={6}>
        {label}
        <kbd
          data-slot="kbd"
          className="inline-flex items-center gap-0.5 font-sans text-[11px] leading-none"
          aria-label="Command B"
        >
          <CommandIcon
            className="size-3"
            strokeWidth={1.5}
            aria-hidden="true"
          />
          <span>B</span>
        </kbd>
      </TooltipContent>
    </Tooltip>
  );
}
