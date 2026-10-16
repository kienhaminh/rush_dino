// Deliberately trusted fixtures: this spike does not admit generated model source.
export const fixtures = {
  dashboard:
    'root = Panel([Summary("Project snapshot", "12 tasks · 8 complete"), TaskTable(), ProgressChart(), Checklist(), OpenProject()])',
  long: 'root = Panel([Summary("Long transcript panel", "200 sample rows"), TaskTable(200), Checklist()])',
  invalid: 'root = UnknownComponent("unsupported")',
  oversized: " ".repeat(65_537),
} as const;
export type Fixture = keyof typeof fixtures;
export const fallback =
  "Project snapshot: 12 tasks, 8 complete. Review the release checklist in the project.";

export type Mount = {
  protocolVersion: 1;
  panelId: string;
  generationId: string;
  fixture: Fixture;
  state: Record<string, unknown>;
  dark: boolean;
};
export type PanelEvent = {
  protocolVersion: 1;
  panelId: string;
  generationId: string;
  eventId: number;
  type: "ready" | "rendered" | "stateChanged" | "openEntity" | "fallback";
  body: Record<string, unknown>;
};

export function validEvent(value: unknown, mount: Mount): value is PanelEvent {
  if (!value || typeof value !== "object") return false;
  const e = value as PanelEvent;
  return (
    e.protocolVersion === 1 &&
    e.panelId === mount.panelId &&
    e.generationId === mount.generationId &&
    Number.isSafeInteger(e.eventId) &&
    e.eventId > 0 &&
    ["ready", "rendered", "stateChanged", "openEntity", "fallback"].includes(
      e.type,
    ) &&
    !!e.body &&
    typeof e.body === "object" &&
    JSON.stringify(e).length < 8192
  );
}
