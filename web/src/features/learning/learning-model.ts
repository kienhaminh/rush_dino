import type {
  ComprehensionCase,
  DerivedRecord,
  DreamChange,
  Effect,
  PinnedInstruction,
} from "./api";

/** Changes shown once decided; the rest of the journal is silent bookkeeping. */
const DECIDED = new Set([
  "applied",
  "approved",
  "rejected",
  "expired",
  "undone",
]);

/** Splits the journal into what waits for the operator, what waits for a second example, and what was decided. */
export function sortJournal(changes: DreamChange[]) {
  const shown = changes.filter((change) => change.operation !== "attach");
  return {
    proposed: shown.filter((change) => change.status === "proposed"),
    waiting: shown.filter((change) => change.status === "waiting"),
    decided: shown.filter((change) => DECIDED.has(change.status)),
  };
}

export type ChangeView = {
  kind: string;
  text: string;
  was: string | null;
  note: string | null;
  appliesTo: string[];
  notFor: string[];
  /** The decided change's outcome, or null while it is pending. */
  outcome: string | null;
  canUndo: boolean;
};

const OPERATIONS: Record<string, string> = {
  add: "New",
  rephrase: "Rephrase",
  retire: "Retire",
  return: "Restore",
  merge: "Merge",
  split: "Split",
  reclassify: "Reclassify",
  flag_conflict: "Conflict in",
};

const OUTCOMES: Record<string, string> = {
  applied: "Applied",
  approved: "Approved",
  rejected: "Rejected",
  expired: "Expired",
  undone: "Undone",
};

const REASONS: Record<string, string> = {
  wrong: "Wrong",
  unclear: "Unclear",
  not_now: "Not now",
};

function humanize(value: string) {
  const words = value.replaceAll("_", " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function kindOf(change: DreamChange, record: DerivedRecord | undefined) {
  const verb = OPERATIONS[change.operation];
  if (!verb) return humanize(change.operation);
  const noun = record?.kind === "memory" ? "memory" : "guidance";
  return `${verb} ${noun}`;
}

function cases(detail: DreamChange["detail"]): ComprehensionCase[] {
  const list = detail?.comprehension;
  return Array.isArray(list)
    ? list.filter(
        (item): item is ComprehensionCase =>
          typeof item?.episode === "string" &&
          typeof item?.expected === "boolean",
      )
    : [];
}

function measured(detail: DreamChange["detail"]): Effect | null {
  const effect = detail?.measured as Effect | undefined;
  return effect && typeof effect.opportunities === "number" ? effect : null;
}

function followed(effect: Effect) {
  return `followed on ${effect.complied} of ${effect.opportunities} opportunities`;
}

function effectNote(effect: Effect | undefined) {
  if (!effect) return null;
  if (effect.verdict === "insufficient_data")
    return "Not enough turns measured yet";
  if (effect.verdict === "harmful")
    return `Harmful on ${effect.harmed} of ${effect.opportunities} opportunities`;
  return `Followed on ${effect.complied} of ${effect.opportunities} opportunities`;
}

function noteOf(
  change: DreamChange,
  pending: boolean,
  effect: Effect | undefined,
) {
  if (!pending) {
    if (change.status === "applied" || change.status === "approved")
      return effectNote(effect);
    const reason = change.reason ? REASONS[change.reason] : undefined;
    return reason ? `Reason: ${reason}` : null;
  }
  const measure = measured(change.detail);
  if (measure)
    return measure.verdict === "low_compliance"
      ? `Low compliance: ${followed(measure)}`
      : effectNote(measure);
  if (change.operation === "retire" && change.reason) return change.reason;
  return change.gateReason;
}

/** What one journal change shows, read with the record it edits. */
export function changeView(
  change: DreamChange,
  records: Map<string, DerivedRecord>,
  effects: Record<string, Effect>,
): ChangeView {
  const record = change.recordId ? records.get(change.recordId) : undefined;
  const pending = change.status === "proposed" || change.status === "waiting";
  const path = change.detail?.path;
  const text =
    change.text ??
    record?.text ??
    (typeof path === "string" ? path : humanize(change.operation));
  const was =
    pending && change.operation === "rephrase" && record?.text !== text
      ? (record?.text ?? null)
      : null;
  const examples = cases(change.detail);
  return {
    kind: kindOf(change, record),
    text,
    was,
    note: noteOf(
      change,
      pending,
      change.recordId ? effects[change.recordId] : undefined,
    ),
    appliesTo: examples
      .filter((item) => item.expected)
      .map((item) => item.episode),
    notFor: examples
      .filter((item) => !item.expected)
      .map((item) => item.episode),
    outcome: pending
      ? null
      : (OUTCOMES[change.status] ?? humanize(change.status)),
    canUndo:
      (change.status === "applied" || change.status === "approved") &&
      !change.undoneAt,
  };
}

/** A pin's scope, claim attribute and whether it reaches its context. */
export function pinLine(pin: PinnedInstruction, projects: Map<string, string>) {
  const parts = [
    pin.projectId ? (projects.get(pin.projectId) ?? "A Project") : "Everywhere",
  ];
  if (pin.attribute) parts.push(pin.attribute);
  if (!pin.delivered)
    parts.push(
      pin.projectId
        ? "Over budget in its Project, not sent"
        : "Over budget in Main, not sent",
    );
  else if (pin.crowdedOutIn.length) {
    const names = pin.crowdedOutIn.map((id) => projects.get(id));
    parts.push(
      names.length <= 2 && names.every(Boolean)
        ? `Not sent in ${names.join(", ")}`
        : "Not sent in some Projects",
    );
  }
  return parts.join(" · ");
}
