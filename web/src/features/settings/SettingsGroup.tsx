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
    <section className="settings-group" aria-label={title || label}>
      {title ? (
        <div className="settings-group-header">
          <h2 className="settings-group-title">{title}</h2>
          {action}
        </div>
      ) : null}
      {description ? (
        <p className="settings-group-description">{description}</p>
      ) : null}
      <Card variant="flush">
        <div className="settings-list">{children}</div>
      </Card>
    </section>
  );
}
