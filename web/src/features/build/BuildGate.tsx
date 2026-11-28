import type { ReactNode } from "react";
import { ErrorNotice } from "@/components/AsyncContent";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { SheetTitle } from "@/components/ui/sheet";

export function BuildGate({
  error,
  children,
}: {
  error: unknown;
  children: ReactNode;
}) {
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 p-6">
      <ErrorNotice error={error} />
      {children}
    </div>
  );
}

/** A sheet's title row with its close button, as ChatInspector draws it. */
export function SheetHeading({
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
