import { cloneElement, type ReactElement, type ReactNode } from "react";
import { SubscriptionQuotaRail } from "./SubscriptionQuotaRail";
import { CommandIcon } from "lucide-react";
import { Link } from "react-router-dom";
import { QuietIcon, type QuietIconName } from "@/components/QuietIcon";
import { Button, buttonVariants } from "@/components/ui/button";
import { Separator } from "@/components/ui/separator";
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
  count?: number;
};

/** One icon in the rail, named by a tooltip on its right. */
function RailButton({
  label,
  hint = label,
  render,
  children,
  active = false,
  className,
}: {
  label: string;
  hint?: ReactNode;
  render: ReactElement<{ className?: string }>;
  children: ReactNode;
  active?: boolean;
  className?: string;
}) {
  const trigger = cloneElement(render, {
    className: buttonVariants({
      variant: active ? "secondary" : "ghost",
      size: "icon-lg",
      className,
    }),
  });

  return (
    <Tooltip>
      <TooltipTrigger render={trigger}>{children}</TooltipTrigger>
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
      <Tooltip>
        <TooltipTrigger
          render={
            <Button
              variant="ghost"
              size="icon-lg"
              className="mb-1"
              nativeButton={false}
              render={<Link to="/chat" />}
              aria-label="RushDino home"
              aria-current={homeActive ? "page" : undefined}
            />
          }
        >
          <img className="size-5" src="/app-icon.png" alt="" />
        </TooltipTrigger>
        <TooltipContent side="right" sideOffset={6}>
          RushDino home
        </TooltipContent>
      </Tooltip>
      <RailButton
        label="Home"
        active={homeActive}
        render={
          <Link
            to="/chat"
            aria-label="Home"
            aria-current={homeActive ? "page" : undefined}
          />
        }
      >
        <QuietIcon name="home" />
      </RailButton>
      <RailButton
        label="Projects"
        active={projectsActive}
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
              className="inline-flex items-center gap-0.5 font-sans text-xs leading-none"
              aria-label="Command K"
            >
              <CommandIcon
                className="size-[12px]"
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
      <Separator className="my-1 max-w-5" aria-hidden="true" />
      {items.map((item) => (
        <RailButton
          key={item.to}
          label={item.label}
          className={item.count ? "relative" : undefined}
          hint={
            item.count
              ? `${item.label} · ${item.count} pending skill reviews`
              : item.label
          }
          render={
            <Link
              to={item.to}
              aria-label={
                item.count
                  ? `${item.label}, ${item.count} pending skill reviews`
                  : item.label
              }
              aria-current={item.active ? "page" : undefined}
            />
          }
        >
          <QuietIcon name={item.icon} />
          {item.count ? (
            <span
              aria-hidden="true"
              className="absolute right-0 top-0 flex min-w-4 h-4 items-center justify-center rounded-full bg-primary px-1 text-xs text-primary-foreground"
            >
              {item.count}
            </span>
          ) : null}
        </RailButton>
      ))}
      <div className="mt-auto flex flex-col items-center gap-1">
        <SubscriptionQuotaRail />
        <RailButton
          label="Settings"
          active={settingsActive}
          className="relative"
          hint={`Settings · ${connection === "connected" ? "Connected" : connection === "offline" ? "Offline" : "Connecting"}`}
          render={
            <Link
              to="/settings"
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
      </div>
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
      <div className="workspace-sidebar-toggle">
        <TooltipTrigger
          render={
            <Button
              type="button"
              variant="ghost"
              size="icon-lg"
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
            className="inline-flex items-center gap-0.5 font-sans text-xs leading-none"
            aria-label="Command B"
          >
            <CommandIcon
              className="size-[12px]"
              strokeWidth={1.5}
              aria-hidden="true"
            />
            <span>B</span>
          </kbd>
        </TooltipContent>
      </div>
    </Tooltip>
  );
}
