import type { ReactNode } from "react";
import { Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from "@/components/ui/input-group";
import { ScrollArea } from "@/components/ui/scroll-area";
import { ErrorNotice } from "@/components/AsyncContent";
import { Modal } from "@/components/Modal";

/** The Brain's left column: a search box over a scrolling list. */
export function BrainList({
  label,
  placeholder,
  query,
  onQuery,
  children,
}: {
  label: string;
  placeholder: string;
  query: string;
  onQuery: (query: string) => void;
  children: ReactNode;
}) {
  return (
    <nav className="brain-list" aria-label={label}>
      <div className="brain-list-search">
        <InputGroup>
          <InputGroupAddon>
            <Search aria-hidden="true" />
          </InputGroupAddon>
          <InputGroupInput
            aria-label={placeholder}
            placeholder={placeholder}
            value={query}
            onChange={(event) => onQuery(event.target.value)}
          />
        </InputGroup>
      </div>
      <ScrollArea className="min-h-0 flex-1">
        <div className="brain-list-body">{children}</div>
      </ScrollArea>
    </nav>
  );
}

export function BrainGroupLabel({
  children,
  count,
  action,
}: {
  children: ReactNode;
  count?: number;
  action?: ReactNode;
}) {
  return (
    <div className="brain-group-label">
      {children}
      {count === undefined ? null : (
        <span className="brain-count">{count}</span>
      )}
      {action ? <span className="brain-group-action">{action}</span> : null}
    </div>
  );
}

export function BrainRow({
  selected,
  onSelect,
  icon,
  children,
  trailing,
}: {
  selected: boolean;
  onSelect: () => void;
  icon: ReactNode;
  children: ReactNode;
  trailing?: ReactNode;
}) {
  return (
    <Button
      type="button"
      variant={selected ? "secondary" : "ghost"}
      size="row"
      aria-current={selected ? "true" : undefined}
      onClick={onSelect}
    >
      <span className="brain-row-icon" aria-hidden="true">
        {icon}
      </span>
      <span className="brain-row-name">{children}</span>
      {trailing}
    </Button>
  );
}

export function BrainCrumb({ items }: { items: string[] }) {
  return (
    <div className="brain-crumb">
      {items.map((item, index) => (
        <span key={item} className="contents">
          {index > 0 ? (
            <span className="brain-crumb-sep" aria-hidden="true">
              /
            </span>
          ) : null}
          {item}
        </span>
      ))}
    </div>
  );
}

/** Asks before an action that cannot be undone. */
export function BrainConfirm({
  title,
  description,
  action,
  busy,
  error,
  onConfirm,
  onClose,
}: {
  title: string;
  description: string;
  action: string;
  busy: boolean;
  error: unknown;
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <Modal
      title={title}
      busy={busy}
      onClose={onClose}
      footer={
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={busy}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button
            type="button"
            variant="destructive"
            disabled={busy}
            onClick={onConfirm}
          >
            {action}
          </Button>
        </div>
      }
    >
      <p className="brain-muted">{description}</p>
      <ErrorNotice error={error} />
    </Modal>
  );
}
