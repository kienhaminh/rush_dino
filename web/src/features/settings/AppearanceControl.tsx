import { useSyncExternalStore } from "react";
import { Monitor, Moon, Sun } from "lucide-react";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import {
  changeAppearance,
  getAppearance,
  subscribeAppearance,
} from "./appearance";
import type { Appearance } from "./appearance";

const appearanceOptions = ["system", "light", "dark"] as const;

export function AppearanceControl({ compact = false }: { compact?: boolean }) {
  const appearance = useSyncExternalStore(subscribeAppearance, getAppearance);
  return (
    <ToggleGroup
      aria-label="Appearance"
      variant="outline"
      size="sm"
      value={[appearance]}
      onValueChange={(values) => {
        const next = values[0] as Appearance | undefined;
        if (next && appearanceOptions.includes(next)) changeAppearance(next);
      }}
    >
      <ToggleGroupItem value="system" aria-label="System" title="System">
        <Monitor data-icon="inline-start" />
        {!compact ? "System" : null}
      </ToggleGroupItem>
      <ToggleGroupItem value="light" aria-label="Light" title="Light">
        <Sun data-icon="inline-start" />
        {!compact ? "Light" : null}
      </ToggleGroupItem>
      <ToggleGroupItem value="dark" aria-label="Dark" title="Dark">
        <Moon data-icon="inline-start" />
        {!compact ? "Dark" : null}
      </ToggleGroupItem>
    </ToggleGroup>
  );
}
