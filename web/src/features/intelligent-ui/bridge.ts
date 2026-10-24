import {
  isPanelState,
  isRecord,
  type PanelEvent,
  type PanelMount,
} from "./types";

/** Tallest content the host will size a panel frame to, in CSS pixels. */
export const maxPanelHeight = 20_000;

const eventTypes = new Set([
  "ready",
  "stateChanged",
  "openEntity",
  "fallback",
  "resize",
]);

export function exactKeys(
  record: Record<string, unknown>,
  keys: string[],
): boolean {
  return (
    Object.keys(record).length === keys.length &&
    keys.every((key) => Object.hasOwn(record, key))
  );
}

/** Checks one message from the panel frame against the mounted generation. */
export function validPanelEvent(
  value: unknown,
  mount: PanelMount,
  lastEventId: number,
  ready: boolean,
): value is PanelEvent {
  if (!isRecord(value)) return false;
  try {
    if (new TextEncoder().encode(JSON.stringify(value)).byteLength > 8192)
      return false;
  } catch {
    return false;
  }
  if (
    !exactKeys(value, [
      "protocolVersion",
      "panelId",
      "generationId",
      "eventId",
      "type",
      "body",
    ]) ||
    value.protocolVersion !== 1 ||
    value.panelId !== mount.panel.panelId ||
    value.generationId !== mount.generationId ||
    !Number.isSafeInteger(value.eventId) ||
    (value.eventId as number) <= lastEventId ||
    typeof value.type !== "string" ||
    !eventTypes.has(value.type) ||
    !isRecord(value.body)
  )
    return false;

  const body = value.body;

  switch (value.type) {
    case "ready":
      return !ready && exactKeys(body, []);
    case "stateChanged":
      return (
        ready &&
        exactKeys(body, ["state"]) &&
        isPanelState(body.state, mount.panel)
      );
    case "openEntity":
      return (
        ready &&
        exactKeys(body, ["actionId"]) &&
        typeof body.actionId === "string" &&
        mount.panel.actions.some((action) => action.id === body.actionId)
      );
    case "fallback":
      return (
        exactKeys(body, ["reason"]) &&
        typeof body.reason === "string" &&
        body.reason.length <= 512
      );
    case "resize":
      return (
        exactKeys(body, ["height"]) &&
        Number.isSafeInteger(body.height) &&
        (body.height as number) >= 0 &&
        (body.height as number) <= maxPanelHeight
      );
    default:
      return false;
  }
}
