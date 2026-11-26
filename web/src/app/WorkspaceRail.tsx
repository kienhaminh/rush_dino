import { cloneElement, type ReactElement, type ReactNode } from "react";
import { SubscriptionQuotaRail } from "./SubscriptionQuotaRail";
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
 * The always-visible icon rail on desktop, topped by the RushDino logo.
 */
export function WorkspaceRail({
  homeActive,
  brainActive = false,
  boardActive = false,
  spacesActive = false,
  items,
  settingsActive,
  connection,
}: {
  homeActive: boolean;
  brainActive?: boolean;
  boardActive?: boolean;
  spacesActive?: boolean;
  items: RailItem[];
  settingsActive: boolean;
  connection: "connecting" | "connected" | "offline";
}) {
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
        label="Brain"
        active={brainActive}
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
        active={boardActive}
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
        label="Spaces"
        active={spacesActive}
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
          <Separator className="my-1 max-w-5" aria-hidden="true" />
          {items.map((item) => (
            <RailButton
              key={item.to}
              label={item.label}
              active={item.active}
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
