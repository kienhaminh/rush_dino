import { Switch } from "@/components/ui/switch";
import { changeDeveloperMode, useDeveloperMode } from "@/lib/developerMode";

export function DeveloperModeControl() {
  const enabled = useDeveloperMode();
  return (
    <Switch
      aria-label="Developer mode"
      checked={enabled}
      onCheckedChange={(checked) => changeDeveloperMode(checked)}
    />
  );
}
