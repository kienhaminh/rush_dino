import { Link } from "react-router-dom";
import { EmptyState, ErrorNotice } from "@/components/AsyncContent";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { SheetTitle } from "@/components/ui/sheet";

export function ResearchGate({
  error,
  title,
  description,
  action,
  pending,
  onAction,
}: {
  error: unknown;
  title: string;
  description: string;
  action: string;
  pending: boolean;
  onAction: () => void;
}) {
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 p-6">
      <ErrorNotice error={error} />
      <EmptyState title={title} description={description}>
        <div className="flex flex-wrap items-center justify-center gap-2">
          <Button onClick={onAction} disabled={pending}>
            {action}
          </Button>
          <Button
            variant="secondary"
            nativeButton={false}
            render={<Link to="/spaces" />}
          >
            Open Spaces
          </Button>
        </div>
      </EmptyState>
    </div>
  );
}

export function ResearchSheetHeading({
  title,
  onClose,
}: {
  title: string;
  onClose: () => void;
}) {
  return (
    <div className="flex items-center justify-between gap-2 px-1">
      <SheetTitle>{title}</SheetTitle>
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={`Close ${title.toLowerCase()}`}
        onClick={onClose}
      >
        <QuietIcon name="close" />
      </Button>
    </div>
  );
}
