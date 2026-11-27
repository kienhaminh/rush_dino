import type { ReactNode } from "react";
import { cn } from "cn";
import { Label } from "@/components/ui/label";

/** A label outside, rows inside one hair-ringed box with a divider between rows. */
export function InspectorSection({
  label,
  action,
  children,
}: {
  label: string;
  /** Sits at the end of the label row: a count, a link or a button. */
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section aria-label={label} className="flex flex-col gap-1.5">
      <div className="flex min-h-4.5 items-center gap-2 px-0.5 text-sm text-subtle-foreground">
        <h3 className="min-w-0 flex-1 truncate">{label}</h3>
        {action}
      </div>
      <div className="flex flex-col overflow-hidden rounded-lg bg-background ring-1 ring-hair [&>*+*]:border-t [&>*+*]:border-border">
        {children}
      </div>
    </section>
  );
}

/** One row of a box: an optional leading mark, a title with an optional meta line, and an end. */
export function InspectorRow({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "flex min-h-[38px] items-center gap-2.5 px-3 py-1.5 text-sm",
        className,
      )}
    >
      {children}
    </div>
  );
}

/** The title and meta line inside an `InspectorRow`. */
export function RowText({
  title,
  meta,
  titleClassName,
  titleHint,
}: {
  title: ReactNode;
  meta?: ReactNode;
  titleClassName?: string;
  titleHint?: string;
}) {
  return (
    <span className="flex min-w-0 flex-1 flex-col">
      <span
        className={cn("truncate text-foreground", titleClassName)}
        title={titleHint}
      >
        {title}
      </span>
      {meta ? (
        <span className="text-xs leading-4 text-subtle-foreground tabular-nums">
          {meta}
        </span>
      ) : null}
    </span>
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
