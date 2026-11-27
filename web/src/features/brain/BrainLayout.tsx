import type { ReactNode } from "react";
import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { useIsMobile } from "@/hooks/use-mobile";
import { usageLevel } from "./brain-model";

/** A tab's body: the main column and, when something is chosen, its inspector. */
export function BrainSplit({
  label,
  children,
  inspector,
  inspectorLabel = "Details",
  onClose = () => undefined,
}: {
  label: string;
  children: ReactNode;
  /** Omitted on tabs that have nothing to inspect. */
  inspector?: ReactNode | null;
  inspectorLabel?: string;
  onClose?: () => void;
}) {
  const narrow = useIsMobile(1024);
  return (
    <div className="brain">
      <ScrollArea className="min-h-0 min-w-0 flex-1">
        <section className="brain-main" aria-label={label}>
          {children}
        </section>
      </ScrollArea>
      {inspector && !narrow ? (
        <aside className="brain-inspector" aria-label={inspectorLabel}>
          <ScrollArea className="min-h-0 flex-1">
            <div className="brain-inspector-body">
              <InspectorClose label={inspectorLabel} onClose={onClose} />
              {inspector}
            </div>
          </ScrollArea>
        </aside>
      ) : null}
      {narrow && inspector !== undefined ? (
        <Sheet
          open={Boolean(inspector)}
          onOpenChange={(open) => {
            if (!open) onClose();
          }}
        >
          <SheetContent showCloseButton={false}>
            <SheetTitle className="sr-only">{inspectorLabel}</SheetTitle>
            <ScrollArea className="min-h-0 flex-1">
              <div className="brain-inspector-body" data-in="sheet">
                <InspectorClose label={inspectorLabel} onClose={onClose} />
                {inspector}
              </div>
            </ScrollArea>
          </SheetContent>
        </Sheet>
      ) : null}
    </div>
  );
}

function InspectorClose({
  label,
  onClose,
}: {
  label: string;
  onClose: () => void;
}) {
  return (
    <div className="brain-inspector-close">
      <Button
        type="button"
        variant="ghost"
        size="icon-sm"
        aria-label={`Close ${label.toLowerCase()}`}
        onClick={onClose}
      >
        <X />
      </Button>
    </div>
  );
}

/** A section title with an optional count, note and trailing control. */
export function BrainHeading({
  title,
  count,
  note,
  action,
  level = 2,
  marker,
}: {
  title: string;
  count?: number;
  note?: string;
  action?: ReactNode;
  level?: 2 | 3;
  marker?: string;
}) {
  const Tag = level === 2 ? "h2" : "h3";
  return (
    <div className="brain-heading" data-level={level}>
      {marker ? (
        <i className="brain-key" data-kind={marker} aria-hidden="true" />
      ) : null}
      <Tag>{title}</Tag>
      {count === undefined ? null : (
        <span className="brain-count">{count}</span>
      )}
      {note ? <span className="brain-note">{note}</span> : null}
      {action ? <span className="brain-heading-action">{action}</span> : null}
    </div>
  );
}

/** An initial in a small round face; names who did something. */
export function BrainAvatar({ name }: { name: string }) {
  return (
    <span className="brain-avatar" title={name} aria-hidden="true">
      {name.charAt(0).toUpperCase()}
    </span>
  );
}

/** Five bars that grow with a usage count. */
export function UsageMeter({ uses }: { uses: number }) {
  const level = usageLevel(uses);
  return (
    <span className="brain-meter" aria-hidden="true">
      {[1, 2, 3, 4, 5].map((bar) => (
        <i key={bar} data-on={bar <= level ? "" : undefined} />
      ))}
    </span>
  );
}

export function BrainStats({
  items,
}: {
  items: { label: string; value: ReactNode }[];
}) {
  return (
    <dl className="brain-stats">
      {items.map((item) => (
        <div key={item.label} className="brain-stat">
          <dt>{item.label}</dt>
          <dd>{item.value}</dd>
        </div>
      ))}
    </dl>
  );
}

/** Label/value rows in the inspector. */
export function BrainFacts({
  items,
}: {
  items: { label: string; value: ReactNode }[];
}) {
  const shown = items.filter(
    (item) =>
      item.value !== null && item.value !== undefined && item.value !== "",
  );
  if (shown.length === 0) return null;
  return (
    <dl className="brain-facts">
      {shown.map((item) => (
        <div key={item.label} className="brain-fact">
          <dt>{item.label}</dt>
          <dd>{item.value}</dd>
        </div>
      ))}
    </dl>
  );
}

export function BrainEmptyNote({ children }: { children: ReactNode }) {
  return <p className="brain-empty-note">{children}</p>;
}
