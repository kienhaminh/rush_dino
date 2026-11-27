import type { ReactNode } from "react";
import { Label } from "@/components/ui/label";

/** A label outside, rows inside one grey card, no dividers. */
export function InspectorSection({
  label,
  action,
  children,
}: {
  label: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section aria-label={label} className="flex flex-col gap-1.5">
      <div className="flex min-h-6 items-center gap-2 px-0.5">
        <h3 className="flex-1 text-sm text-subtle-foreground">{label}</h3>
        {action}
      </div>
      <div className="flex flex-col rounded-xl bg-item py-1">{children}</div>
    </section>
  );
}

export function InspectorRow({ children }: { children: ReactNode }) {
  return (
    <div className="flex min-h-9 items-center gap-2.5 px-3 py-1.5 text-sm">
      {children}
    </div>
  );
}

/** A labelled form control in a Build panel. */
export function FormField({
  id,
  label,
  children,
}: {
  id: string;
  label: string;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-col gap-1">
      <Label htmlFor={id}>{label}</Label>
      {children}
    </div>
  );
}
