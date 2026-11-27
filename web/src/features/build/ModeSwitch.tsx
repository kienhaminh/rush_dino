import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { BuildExecutionMode } from "./api";

/** Auto-run vs Review plan first, as a segmented control. */
export function ModeSwitch({
  label,
  mode,
  onChange,
  disabled = false,
}: {
  label: string;
  mode: BuildExecutionMode;
  onChange: (mode: BuildExecutionMode) => void;
  disabled?: boolean;
}) {
  return (
    <ToggleGroup
      aria-label={label}
      variant="segmented"
      spacing={1}
      size="sm"
      value={[mode]}
      disabled={disabled}
      onValueChange={(values) => {
        // Clicking the chosen segment empties the value; keep the mode.
        const next = values[0];
        if ((next === "auto_run" || next === "confirm_plan") && next !== mode) {
          onChange(next);
        }
      }}
    >
      <ToggleGroupItem value="auto_run">Auto-run</ToggleGroupItem>
      <ToggleGroupItem value="confirm_plan">Review plan first</ToggleGroupItem>
    </ToggleGroup>
  );
}
