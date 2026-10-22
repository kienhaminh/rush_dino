import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../../components/ui/select";
import type { Fixture } from "./fixtures";

const fixtureOptions: { value: Fixture; label: string }[] = [
  { value: "dashboard", label: "Dashboard" },
  { value: "long", label: "200 rows" },
  { value: "invalid", label: "Invalid source" },
  { value: "oversized", label: "Oversized source" },
];
const countOptions = [0, 1, 2].map((count) => ({
  value: String(count),
  label: String(count),
}));

export function HostControls({
  count,
  fixture,
  onCountChange,
  onFixtureChange,
}: {
  count: number;
  fixture: Fixture;
  onCountChange: (count: number) => void;
  onFixtureChange: (fixture: Fixture) => void;
}) {
  return (
    <div className="toolbar-fields">
      <label>
        Panels
        <Select
          items={countOptions}
          value={String(count)}
          onValueChange={(value) => {
            if (typeof value === "string") onCountChange(Number(value));
          }}
        >
          <SelectTrigger aria-label="Panels" className="w-24">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {countOptions.map((option) => (
                <SelectItem key={option.value} value={option.value}>
                  {option.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
      </label>
      <label>
        Fixture
        <Select
          items={fixtureOptions}
          value={fixture}
          onValueChange={(value) => {
            const selected = fixtureOptions.find(
              (option) => option.value === value,
            );
            if (selected) onFixtureChange(selected.value);
          }}
        >
          <SelectTrigger aria-label="Fixture" className="w-40">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {fixtureOptions.map((option) => (
                <SelectItem key={option.value} value={option.value}>
                  {option.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
      </label>
    </div>
  );
}
