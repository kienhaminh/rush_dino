import type { ReactNode } from "react";
import "./runtime-panel.css";

/** A label above one grouped box, with an optional count at the end. */
export function PanelSection({
  title,
  summary,
  children,
}: {
  title: string;
  summary?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="panel-section" aria-label={title}>
      <div className="panel-section-head">
        <h3 className="panel-section-label">{title}</h3>
        {summary ? <span>{summary}</span> : null}
      </div>
      {children}
    </section>
  );
}

/** One labelled value inside a panel box. */
export function PanelField({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  return (
    <div className="panel-field">
      <dt className="panel-field-label">{label}</dt>
      <dd className="panel-field-value">{children}</dd>
    </div>
  );
}
