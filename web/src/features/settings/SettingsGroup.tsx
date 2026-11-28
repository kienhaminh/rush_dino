import type { ReactNode } from "react";
import { Card } from "@/components/ui/card";

/**
 * A grouped list: the section label sits outside, the rows inside one card
 * with no dividers (docs/design.md §5.1).
 */
export function SettingsGroup({
  title,
  label,
  description,
  action,
  children,
}: {
  /** The visible section label. */
  title?: string;
  /** The accessible name when the group has no visible label. */
  label?: string;
  /** A short note under the section label. */
  description?: ReactNode;
  /** A control beside the section label, such as "Check again". */
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section
      className="flex min-w-0 flex-col gap-2"
      aria-label={title || label}
    >
      {title ? (
        <div className="flex min-h-6 items-center justify-between gap-3 px-0.5">
          <h2 className="m-0 text-sm font-normal text-subtle-foreground">
            {title}
          </h2>
          {action}
        </div>
      ) : null}
      {description ? (
        <p className="-mt-1 max-w-[560px] px-0.5 text-sm text-subtle-foreground">
          {description}
        </p>
      ) : null}
      <Card variant="flush">
        <div className="px-4 py-1 max-md:px-3">{children}</div>
      </Card>
    </section>
  );
}
