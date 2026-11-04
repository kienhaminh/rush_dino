import { useState, type ReactNode } from "react";
import { Check, ChevronDown, X } from "lucide-react";
import type { RailStatus } from "./rail-status";
import "./task-detail.css";

export function StatusTag({
  status,
  children,
}: {
  status: RailStatus;
  children: ReactNode;
}) {
  return (
    <span className="td-tag" data-st={status}>
      {children}
    </span>
  );
}

/** One rail entry: Preparation or a phase, with its steps folded below. */
export function RailPhase({
  status,
  title,
  kind,
  tag,
  time,
  meta,
  note,
  defaultOpen,
  label,
  children,
}: {
  status: RailStatus;
  title: ReactNode;
  kind?: string;
  tag?: ReactNode;
  time?: string;
  meta: ReactNode;
  note?: ReactNode;
  defaultOpen: boolean;
  label: string;
  children?: ReactNode;
}) {
  const [open, setOpen] = useState(defaultOpen);
  return (
    <section className="td-ph" data-st={status} aria-label={label}>
      <div className="td-phh" data-open={open}>
        <span className="td-mk" data-st={status} aria-hidden="true">
          {status === "done" ? <Check /> : status === "failed" ? <X /> : null}
        </span>
        <h2 className="td-phh-t">
          {title}
          {kind ? <span className="td-kind">{kind}</span> : null}
        </h2>
        <span className="td-r">
          <span>{tag}</span>
          <time className="td-time">{time ?? ""}</time>
          {children ? (
            <button
              type="button"
              className="td-chev outline-none focus-visible:ring-2 focus-visible:ring-ring/65"
              aria-expanded={open}
              aria-label={open ? `Hide ${label} steps` : `Show ${label} steps`}
              onClick={() => setOpen(!open)}
            >
              <ChevronDown aria-hidden="true" />
            </button>
          ) : (
            <span />
          )}
        </span>
        <span className="td-phm">{meta}</span>
        {note ? <p className="td-note">{note}</p> : null}
      </div>
      {children && open ? <div className="td-pb">{children}</div> : null}
    </section>
  );
}

/** One step on the rail. Its details open below it. */
export function RailStep({
  status,
  title,
  tag,
  time,
  note,
  children,
  open,
}: {
  status: RailStatus;
  title: string;
  tag?: ReactNode;
  time?: string;
  note?: ReactNode;
  children?: ReactNode;
  open?: boolean;
}) {
  const [expanded, setExpanded] = useState(Boolean(open));
  const foldable = Boolean(children) && open === undefined;
  const shown = open ?? expanded;
  return (
    <li className="td-s" data-st={status}>
      <span className="td-s-t" title={title}>
        {title}
      </span>
      <span className="td-r">
        <span>{tag}</span>
        <time className="td-time">{time ?? ""}</time>
        {foldable ? (
          <button
            type="button"
            className="td-chev outline-none focus-visible:ring-2 focus-visible:ring-ring/65"
            aria-expanded={shown}
            aria-label={
              shown ? `Hide ${title} details` : `Show ${title} details`
            }
            onClick={() => setExpanded(!expanded)}
          >
            <ChevronDown aria-hidden="true" />
          </button>
        ) : (
          <span />
        )}
      </span>
      {note ? <small>{note}</small> : null}
      {children && shown ? <div className="td-s-body">{children}</div> : null}
    </li>
  );
}
