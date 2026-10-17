import { useSyncExternalStore } from "react";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import {
  changeAppearance,
  getAppearance,
  subscribeAppearance,
} from "./appearance";
import type { Appearance } from "./appearance";

const appearanceOptions = ["system", "light", "dark"] as const;

export function AppearanceControl() {
  const appearance = useSyncExternalStore(subscribeAppearance, getAppearance);
  return (
    <ToggleGroup
      aria-label="Appearance"
      className="settings-appearance"
      variant="default"
      spacing={1}
      size="sm"
      value={[appearance]}
      onValueChange={(values) => {
        const next = values[0] as Appearance | undefined;
        if (next && appearanceOptions.includes(next)) changeAppearance(next);
      }}
    >
      <ToggleGroupItem value="system" aria-label="System" title="System">
        System
      </ToggleGroupItem>
      <ToggleGroupItem value="light" aria-label="Light" title="Light">
        Light
      </ToggleGroupItem>
      <ToggleGroupItem value="dark" aria-label="Dark" title="Dark">
        Dark
      </ToggleGroupItem>
    </ToggleGroup>
  );
}
