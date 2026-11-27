import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { BuildDispatchMode, BuildExecutionMode } from "./api";

/** One choice out of a few, as a segmented control. */
function SegmentSwitch<T extends string>({
  label,
  value,
  options,
  onChange,
  disabled = false,
}: {
  label: string;
  value: T;
  options: readonly { value: T; label: string }[];
  onChange: (value: T) => void;
  disabled?: boolean;
}) {
  return (
    <ToggleGroup
      aria-label={label}
      variant="segmented"
      spacing={1}
      size="sm"
      value={[value]}
      disabled={disabled}
      onValueChange={(values) => {
        // Clicking the chosen segment empties the value; keep the choice.
        const next = options.find((option) => option.value === values[0]);
        if (next && next.value !== value) onChange(next.value);
      }}
    >
      {options.map((option) => (
        <ToggleGroupItem key={option.value} value={option.value}>
          {option.label}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}

const executionOptions = [
  { value: "auto_run", label: "Auto-run" },
  { value: "confirm_plan", label: "Review plan first" },
] as const;

const dispatchOptions = [
  { value: "main_coordinator", label: "Main delegates" },
  { value: "assigned_bots", label: "Assigned bots auto-read" },
] as const;

/** Auto-run vs Review plan first. */
export function ModeSwitch({
  label,
  mode,
  onChange,
  disabled,
}: {
  label: string;
  mode: BuildExecutionMode;
  onChange: (mode: BuildExecutionMode) => void;
  disabled?: boolean;
}) {
  return (
    <SegmentSwitch
      label={label}
      value={mode}
      options={executionOptions}
      onChange={onChange}
      disabled={disabled}
    />
  );
}

/** Main delegates vs the project's assigned bots reading the prompt directly. */
export function DispatchSwitch({
  label,
  mode,
  onChange,
  disabled,
}: {
  label: string;
  mode: BuildDispatchMode;
  onChange: (mode: BuildDispatchMode) => void;
  disabled?: boolean;
}) {
  return (
    <SegmentSwitch
      label={label}
      value={mode}
      options={dispatchOptions}
      onChange={onChange}
      disabled={disabled}
    />
  );
}
