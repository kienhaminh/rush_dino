import type { KeyboardEvent, ReactNode } from "react";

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
  const move = (event: KeyboardEvent, index: number) => {
    const step =
      event.key === "ArrowRight" || event.key === "ArrowDown"
        ? 1
        : event.key === "ArrowLeft" || event.key === "ArrowUp"
          ? -1
          : 0;
    if (!step) return;
    event.preventDefault();
    const next = options[(index + step + options.length) % options.length]!;
    onChange(next.value);
    const radios =
      event.currentTarget.parentElement?.querySelectorAll<HTMLElement>(
        '[role="radio"]',
      );
    radios?.[options.indexOf(next)]?.focus();
  };
  return (
    <div className="header-view-switch" role="radiogroup" aria-label={label}>
      {options.map((option, index) => (
        <button
          key={option.value}
          type="button"
          role="radio"
          aria-checked={option.value === value}
          tabIndex={option.value === value ? 0 : -1}
          onClick={() => onChange(option.value)}
          onKeyDown={(event) => move(event, index)}
        >
          {option.icon}
          <span className="header-view-label">{option.label}</span>
        </button>
      ))}
    </div>
  );
}
