import type { ReactNode } from "react";
import "../runtime-panel.css";

/** A label above one grouped box, with an optional action at the end. */
export function PanelSection({
  title,
  action,
  children,
}: {
  title: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="flex flex-col gap-1.5" aria-label={title}>
      <div className="flex items-center justify-between gap-2 px-0.5">
        <h3 className="text-sm font-normal text-subtle-foreground">{title}</h3>
        {action}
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
    <div className="flex flex-col gap-0.5 p-2">
      <dt className="text-sm text-subtle-foreground">{label}</dt>
      <dd className="text-base break-words text-foreground">{children}</dd>
    </div>
  );
}
