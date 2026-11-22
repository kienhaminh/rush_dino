import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { changeDeveloperMode, useDeveloperMode } from "./developerMode";

export function DeveloperModeControl() {
  const enabled = useDeveloperMode();
  return (
    <ToggleGroup
      aria-label="Developer mode"
      variant="segmented"
      spacing={1}
      size="sm"
      value={[enabled ? "on" : "off"]}
      onValueChange={(values) => {
        const next = values[0];
        if (next === "on" || next === "off") changeDeveloperMode(next === "on");
      }}
    >
      <ToggleGroupItem value="off" aria-label="Off" title="Off">
        Off
      </ToggleGroupItem>
      <ToggleGroupItem value="on" aria-label="On" title="On">
        On
      </ToggleGroupItem>
    </ToggleGroup>
  );
}
