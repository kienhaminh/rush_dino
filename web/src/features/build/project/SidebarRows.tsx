import type { ReactNode } from "react";
import { Folder, MessageCircle, Pin, PinOff } from "lucide-react";
import { StatusDot } from "@/components/ui/status-dot";
import { cn } from "@/lib/utils";
import type { BuildRepo, BuildSession } from "../api";
import { statusLabel, statusTone } from "../buildMeta";

const rowClass =
  "flex h-7.5 w-full min-w-0 items-center gap-2.5 rounded-lg px-2 text-left text-sm text-foreground transition-colors duration-(--motion-press) outline-none hover:bg-muted hover:duration-0 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring";
const iconClass = "size-4 shrink-0 text-muted-foreground";

export function SectionLabel({ children }: { children: ReactNode }) {
  return (
    <h2 className="mt-3.5 flex h-7 items-center px-2 text-sm text-subtle-foreground">
      {children}
    </h2>
  );
}

export function PinnedProjectRow({
  repo,
  onSelect,
  onUnpin,
}: {
  repo: BuildRepo;
  onSelect: () => void;
  onUnpin: () => void;
}) {
  return (
    <li className="group relative">
      <button
        type="button"
        className={cn(rowClass, "pr-8")}
        onClick={onSelect}
      >
        <Folder className={iconClass} strokeWidth={1.75} aria-hidden="true" />
        <span className="min-w-0 flex-1 truncate">{repo.name}</span>
      </button>
      <PinButton pinned name={repo.name} onClick={onUnpin} />
    </li>
  );
}

export function SessionRow({
  session,
  selected,
  icon = false,
  projectName,
  onSelect,
}: {
  session: BuildSession;
  selected: boolean;
  /** Pinned and Latest threads carry a thread icon; tree rows are indented instead. */
  icon?: boolean;
  /** Shown after the title in the Latest list, which mixes projects. */
  projectName?: string;
  onSelect: () => void;
}) {
  const tone = statusTone(session.status);
  return (
    <button
      type="button"
      onClick={onSelect}
      aria-current={selected ? "page" : undefined}
      className={cn(
        rowClass,
        "aria-[current=page]:bg-sidebar-accent",
        !icon && "pl-8.5",
        // Keep the project name clear of the pin button.
        projectName && "pr-8",
      )}
    >
      {icon ? (
        <MessageCircle
          className={iconClass}
          strokeWidth={1.75}
          aria-hidden="true"
        />
      ) : null}
      <span className="min-w-0 flex-1 truncate">{session.title}</span>
      {projectName ? (
        <span className="max-w-24 shrink-0 truncate text-xs text-subtle-foreground">
          <span className="sr-only">, </span>
          {projectName}
        </span>
      ) : null}
      <span className="sr-only">, {statusLabel(session.status)}</span>
      {tone === "idle" ? null : (
        // A live state pulses (design.md Motion); the wrapper carries it.
        <span
          aria-hidden="true"
          className={cn(
            "flex shrink-0 group-focus-within:invisible group-hover:invisible",
            tone === "running" && "animate-live motion-reduce:animate-none",
          )}
        >
          <StatusDot status={tone} />
        </span>
      )}
    </button>
  );
}

/** Shown, and tappable, only while its row is hovered or focused, so a tap on a row never pins it. */
export function PinButton({
  pinned,
  name,
  onClick,
}: {
  pinned: boolean;
  name: string;
  onClick: () => void;
}) {
  const Icon = pinned ? PinOff : Pin;
  return (
    <button
      type="button"
      aria-label={`${pinned ? "Unpin" : "Pin"} ${name}`}
      title={pinned ? "Unpin" : "Pin"}
      onClick={onClick}
      className="pointer-events-none absolute top-1/2 right-1.5 grid size-5.5 -translate-y-1/2 place-items-center rounded-sm text-icon opacity-0 outline-none group-focus-within:pointer-events-auto group-focus-within:opacity-100 group-hover:pointer-events-auto group-hover:opacity-100 hover:bg-sidebar-accent hover:text-foreground focus-visible:opacity-100 focus-visible:outline-2 focus-visible:outline-ring"
    >
      <Icon className="size-3.5" aria-hidden="true" />
    </button>
  );
}
