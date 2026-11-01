import type { ReactNode } from "react";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";

type ViewOption<T extends string> = {
  value: T;
  label: string;
  icon: ReactNode;
};

/** The one segmented switch a page uses in the title bar to change view. */
export function HeaderViewSwitch<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  options: readonly ViewOption<T>[];
  onChange: (value: T) => void;
}) {
  return (
    <ToggleGroup
      variant="segmented"
      size="sm"
      value={[value]}
      aria-label={label}
      onValueChange={(values) => {
        const selected = options.find((option) => option.value === values[0]);
        if (selected) onChange(selected.value);
      }}
    >
      {options.map((option) => (
        <ToggleGroupItem key={option.value} value={option.value}>
          {option.icon}
          <span className="max-md:sr-only">{option.label}</span>
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
