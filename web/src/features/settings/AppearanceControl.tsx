import { useSyncExternalStore } from "react";
import { Monitor, Moon, Sun } from "lucide-react";
import {
  changeAppearance,
  getAppearance,
  subscribeAppearance,
} from "./appearance";
export function AppearanceControl() {
  const appearance = useSyncExternalStore(subscribeAppearance, getAppearance);
  const Icon =
    appearance === "system" ? Monitor : appearance === "light" ? Sun : Moon;
  return (
    <button
      className="appearance-button"
      aria-label={`Appearance: ${appearance}. Click to change.`}
      title={`Appearance: ${appearance}`}
      onClick={() => {
        const current = getAppearance();
        changeAppearance(
          current === "system"
            ? "light"
            : current === "light"
              ? "dark"
              : "system",
        );
      }}
    >
      <Icon size={16} />
      <span>
        {appearance[0]?.toUpperCase()}
        {appearance.slice(1)}
      </span>
    </button>
  );
}
