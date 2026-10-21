import type { ComponentProps, ReactNode } from "react";
import { QuietIcon, type QuietIconName } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";

/** The one icon button every title-bar control uses, named by a tooltip. */
export function HeaderIconButton({
  label,
  hint = label,
  icon,
  iconClassName,
  ...props
}: {
  label: string;
  hint?: ReactNode;
  icon: QuietIconName;
  iconClassName?: string;
} & Omit<ComponentProps<"button">, "children">) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={label}
            data-header-control=""
            {...props}
          />
        }
      >
        <QuietIcon name={icon} className={iconClassName} />
      </TooltipTrigger>
      <TooltipContent side="bottom">{hint}</TooltipContent>
    </Tooltip>
  );
}
