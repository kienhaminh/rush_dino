import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";

export type FormSelectOption = { value: string; label: string };

/** A ui Select for the bot and routine forms. With `name`, its value goes
 * into the form's FormData like a native select's. `id` sits on the trigger,
 * so a FieldLabel's `htmlFor` names it. */
export function FormSelect({
  id,
  name,
  options,
  value,
  defaultValue,
  onValueChange,
  required,
}: {
  id: string;
  name?: string;
  options: FormSelectOption[];
  value?: string;
  defaultValue?: string;
  onValueChange?: (value: string) => void;
  required?: boolean;
}) {
  return (
    <Select
      name={name}
      items={options}
      value={value}
      defaultValue={defaultValue}
      required={required}
      onValueChange={(next) => {
        if (typeof next === "string") onValueChange?.(next);
      }}
    >
      <SelectTrigger id={id} className="w-full min-w-0">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectGroup>
          {options.map((option) => (
            <SelectItem key={option.value} value={option.value}>
              {option.label}
            </SelectItem>
          ))}
        </SelectGroup>
      </SelectContent>
    </Select>
  );
}
