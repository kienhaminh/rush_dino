import { cloneElement, type ReactElement, type ReactNode } from "react";
import { SubscriptionQuotaRail } from "./SubscriptionQuotaRail";
import { Link } from "react-router-dom";
import { QuietIcon, type QuietIconName } from "@/components/QuietIcon";
import { buttonVariants } from "@/components/ui/button";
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
};

/** One icon in the rail, named by a tooltip on its right. */
function RailButton({
  label,
  hint = label,
  render,
  children,
  className,
}: {
  label: string;
  hint?: ReactNode;
  render: ReactElement<{ className?: string }>;
  children: ReactNode;
  className?: string;
}) {
  const trigger = cloneElement(render, {
    className: buttonVariants({
      variant: "rail",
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
 * The always-visible icon rail on desktop: Home, Brain, Board, Channels,
 * Spaces, the
 * enabled Space screens, then quota and Settings at the bottom.
 */
export function WorkspaceRail({
  homeActive,
  brainActive = false,
  boardActive = false,
  channelsActive = false,
  spacesActive = false,
  items,
  settingsActive,
  connection,
}: {
  homeActive: boolean;
  brainActive?: boolean;
  boardActive?: boolean;
  channelsActive?: boolean;
  spacesActive?: boolean;
  items: RailItem[];
  settingsActive: boolean;
  connection: "connecting" | "connected" | "offline";
}) {
  return (
    <nav className="workspace-rail" aria-label="Workspace shortcuts">
      <RailButton
        label="Home"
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
        label="Brain"
        render={
          <Link
            to="/brain"
            aria-label="Brain"
            aria-current={brainActive ? "page" : undefined}
          />
        }
      >
        <QuietIcon name="brain" />
      </RailButton>
      <RailButton
        label="Board"
        render={
          <Link
            to="/board"
            aria-label="Board"
            aria-current={boardActive ? "page" : undefined}
          />
        }
      >
        <QuietIcon name="kanban" />
      </RailButton>
      <RailButton
        label="Channels"
        render={
          <Link
            to="/channels"
            aria-label="Channels"
            aria-current={channelsActive ? "page" : undefined}
          />
        }
      >
        <QuietIcon name="channels" />
      </RailButton>
      <RailButton
        label="Spaces"
        render={
          <Link
            to="/spaces"
            aria-label="Spaces"
            aria-current={spacesActive ? "page" : undefined}
          />
        }
      >
        <QuietIcon name="spaces" />
      </RailButton>
      {items.length > 0 ? (
        <>
          <Separator className="my-1 data-horizontal:w-5" />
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
        </>
      ) : null}
      <div className="mt-auto flex flex-col items-center gap-1">
        <SubscriptionQuotaRail />
        <RailButton
          label="Settings"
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
