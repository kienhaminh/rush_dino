import type { BuildSession } from "../api";
import { PinButton, SectionLabel, SessionRow } from "./SidebarRows";

export function LatestSessionList({
  items,
  needle,
  activeSessionId,
  onSelectSession,
  onPin,
}: {
  items: { session: BuildSession; projectName: string }[];
  needle: string;
  activeSessionId?: string;
  onSelectSession: (sessionId: string) => void;
  onPin: (target: { kind: "project" | "session"; id: string }, pinned: boolean) => void;
}) {
  return (
    <section aria-label="Latest" className="flex flex-col">
      <SectionLabel>Latest Sessions</SectionLabel>
      {items.length === 0 ? (
        <p className="px-2 py-1.5 text-sm text-muted-foreground">
          {needle
            ? "No project or thread matches."
            : "No threads yet. Start one with the + button."}
        </p>
      ) : (
        <ul aria-label="Latest sessions" className="flex flex-col">
          {items.map(({ session, projectName }) => (
            <li key={session.id} className="group relative">
              <SessionRow
                session={session}
                selected={session.id === activeSessionId}
                icon
                projectName={projectName}
                onSelect={() => onSelectSession(session.id)}
              />
              <PinButton
                pinned={Boolean(session.pinnedAt)}
                name={session.title}
                onClick={() =>
                  onPin(
                    { kind: "session", id: session.id },
                    !session.pinnedAt,
                  )
                }
              />
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
