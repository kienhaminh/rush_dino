import type { ComponentProps, ReactNode } from "react";
import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

export function Modal({
  title,
  busy = false,
  onClose,
  children,
  footer,
  finalFocus,
}: {
  title: string;
  busy?: boolean;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  finalFocus?: ComponentProps<typeof DialogContent>["finalFocus"];
}) {
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        finalFocus={finalFocus}
        className="flex max-h-[90dvh] flex-col overflow-hidden sm:max-w-xl"
      >
        <DialogHeader className="shrink-0 flex-row items-center justify-between">
          <DialogTitle className="min-w-0" title={title}>
            <span className="line-clamp-2 break-words">{title}</span>
          </DialogTitle>
          <Button
            variant="ghost"
            size="icon-sm"
            className="shrink-0"
            disabled={busy}
            aria-label="Close dialog"
            onClick={onClose}
          >
            <X />
          </Button>
        </DialogHeader>
        <ScrollArea
          className="min-h-0"
          viewportProps={{
            "aria-label": `${title} content`,
            className: footer
              ? "max-h-[calc(90dvh-12rem)]"
              : "max-h-[calc(90dvh-7rem)]",
          }}
        >
          {children}
        </ScrollArea>
        {footer ? (
          <div
            className="shrink-0 border-t border-hair pt-3"
            data-slot="modal-footer"
          >
            {footer}
          </div>
        ) : null}
      </DialogContent>
    </Dialog>
  );
}
