import { useId, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NumberInput } from "@/components/ui/number-input";
import { Textarea } from "@/components/ui/textarea";
import { Checkbox } from "@/components/ui/checkbox";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Field,
  FieldLabel,
  FieldDescription,
  FieldContent,
  FieldGroup,
  FieldSet,
  FieldLegend,
  FieldError,
} from "@/components/ui/field";
import { messageOf } from "@/lib/http";
import type { FormSpec, InputField } from "@/features/chat/api";

type Answer = string | number | boolean | string[] | null;
type Answers = Record<string, Answer>;

function fieldValue(
  field: InputField,
  value: Answer | undefined,
): Answer | undefined {
  if (field.type === "boolean" || field.type === "checkbox")
    return value === true;
  if (field.type === "multiselect") return Array.isArray(value) ? value : [];
  if (value == null || value === "") return undefined;
  if (field.type === "number") return Number(value);
  return value;
}

function activeAnswers(fields: InputField[], answers: Answers) {
  const values: Answers = Object.create(null);
  const visible: InputField[] = [];
  for (const field of fields) {
    const condition = field.visibleWhen;
    if (
      condition &&
      (!Object.hasOwn(values, condition.field) ||
        JSON.stringify(values[condition.field]) !==
          JSON.stringify(condition.equals))
    )
      continue;
    visible.push(field);
    const value = fieldValue(field, answers[field.name]);
    if (value !== undefined) values[field.name] = value;
  }
  return { values, visible };
}

function FormField({
  field,
  prefix,
  value,
  disabled,
  allowOther,
  onChange,
}: {
  field: InputField;
  prefix: string;
  value: Answer | undefined;
  disabled: boolean;
  allowOther: boolean;
  onChange: (value: Answer) => void;
}) {
  const id = `${prefix}-${useId()}`;
  const descriptionId = `${id}-description`;
  const isOption = (value: string) =>
    field.options?.some((option) => option.value === value) ?? false;
  const [other, setOther] = useState(() =>
    Array.isArray(value)
      ? (value.find((item) => !isOption(item)) ?? "")
      : typeof value === "string" && !isOption(value)
        ? value
        : "",
  );
  const [selected, setSelected] = useState(() =>
    Array.isArray(value) ? value.filter(isOption) : [],
  );
  const common = {
    id,
    name: field.name,
    required: field.required && field.type !== "boolean",
    disabled,
    "aria-describedby": field.description ? descriptionId : undefined,
  };
  const isBoolean = field.type === "boolean" || field.type === "checkbox";
  const label = (
    <FieldLabel htmlFor={id}>
      {field.label}
      {field.required && <span aria-hidden="true"> *</span>}
    </FieldLabel>
  );
  let control: ReactNode;
  if (isBoolean) {
    control = (
      <Checkbox
        {...common}
        checked={value === true}
        onCheckedChange={onChange}
      />
    );
  } else if (field.type === "radio") {
    control = (
      <RadioGroup
        {...common}
        aria-labelledby={`${id}-label`}
        value={typeof value === "string" ? value : null}
        onValueChange={(next) => onChange(next as string)}
      >
        {field.options.map((option, index) => (
          <Field key={option.value} orientation="horizontal">
            <RadioGroupItem id={`${id}-${index}`} value={option.value} />
            <FieldLabel htmlFor={`${id}-${index}`}>{option.label}</FieldLabel>
          </Field>
        ))}
      </RadioGroup>
    );
  } else if (field.type === "select" || field.type === "multiselect") {
    const multiple = field.type === "multiselect";
    control = (
      <>
        <Select
          {...common}
          required={common.required && !(allowOther && other.trim())}
          multiple={multiple}
          items={field.options}
          value={
            multiple
              ? selected
              : !other && typeof value === "string" && isOption(value)
                ? value
                : null
          }
          onValueChange={(next) => {
            if (!multiple) setOther("");
            else setSelected(next as string[]);
            onChange(
              multiple && allowOther && other.trim()
                ? [...new Set([...(next as string[]), other])]
                : next,
            );
          }}
        >
          <SelectTrigger className="w-full min-w-0">
            <span className="min-w-0 flex-1 truncate">
              <SelectValue placeholder={field.placeholder ?? "Choose…"} />
            </span>
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {field.options.map((option) => (
                <SelectItem
                  key={option.value}
                  value={option.value}
                  className="[&>div:first-child]:min-w-0 [&>div:first-child]:whitespace-normal [&>div:first-child]:break-words"
                >
                  {option.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
        {allowOther && (
          <Field>
            <FieldLabel htmlFor={`${id}-other`}>
              Other for {field.label}
            </FieldLabel>
            <Input
              id={`${id}-other`}
              placeholder="Other…"
              disabled={disabled}
              value={other}
              maxLength={4096}
              onChange={(event) => {
                const text = event.target.value;
                setOther(text);
                onChange(
                  multiple
                    ? [
                        ...new Set([
                          ...selected,
                          ...(text.trim() ? [text] : []),
                        ]),
                      ]
                    : text,
                );
              }}
            />
          </Field>
        )}
      </>
    );
  } else if (field.type === "textarea") {
    control = (
      <Textarea
        {...common}
        placeholder={field.placeholder}
        value={typeof value === "string" ? value : ""}
        onChange={(event) => onChange(event.target.value)}
        minLength={field.minLength}
        maxLength={field.maxLength ?? 4096}
        rows={3}
      />
    );
  } else if (field.type === "number") {
    control = (
      <NumberInput
        {...common}
        placeholder={field.placeholder}
        decimalScale={0}
        allowNegative={field.min === undefined || field.min < 0}
        thousandSeparator=","
        value={
          typeof value === "string" || typeof value === "number" ? value : ""
        }
        onValueChange={({ value: raw }) => onChange(raw)}
      />
    );
  } else {
    control = (
      <Input
        {...common}
        placeholder={field.placeholder}
        type={field.type === "date" ? "date" : "text"}
        value={
          typeof value === "string" || typeof value === "number" ? value : ""
        }
        onChange={(event) => onChange(event.target.value)}
        min={field.min}
        max={field.max}
        minLength={field.minLength}
        maxLength={
          field.type === "text" ? (field.maxLength ?? 4096) : undefined
        }
      />
    );
  }
  if (field.type === "radio")
    return (
      <FieldSet>
        <FieldLegend id={`${id}-label`} variant="label">
          {field.label}
          {field.required ? " *" : ""}
        </FieldLegend>
        {control}
        {field.description && (
          <FieldDescription id={descriptionId}>
            {field.description}
          </FieldDescription>
        )}
      </FieldSet>
    );
  if (isBoolean)
    return (
      <Field orientation="horizontal">
        {control}
        <FieldContent>
          {label}
          {field.description && (
            <FieldDescription id={descriptionId}>
              {field.description}
            </FieldDescription>
          )}
        </FieldContent>
      </Field>
    );
  return (
    <Field>
      {label}
      {control}
      {field.description && (
        <FieldDescription id={descriptionId}>
          {field.description}
        </FieldDescription>
      )}
    </Field>
  );
}

export function AgentForm({
  spec,
  prefix,
  pending,
  error,
  onSubmit,
  onCancel,
  children,
}: {
  spec: FormSpec;
  prefix: string;
  pending: boolean;
  error: unknown;
  onSubmit: (values: Answers) => void;
  onCancel: () => void;
  children?: ReactNode;
}) {
  const [answers, setAnswers] = useState<Answers>(() =>
    Object.fromEntries(
      spec.fields.map((field) => [field.name, field.defaultValue ?? null]),
    ),
  );
  const { visible, values } = activeAnswers(spec.fields, answers);
  const groups = [
    { id: undefined, title: undefined, description: undefined },
    ...(spec.sections ?? []),
  ];
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit(values);
      }}
    >
      {children}
      <FieldSet disabled={pending} className="min-w-0">
        {groups.map((section) => {
          const fields = visible.filter(
            (field) => field.section === section.id,
          );
          if (!fields.length) return null;
          return (
            <FieldSet
              key={
                section.id === undefined
                  ? "unsectioned"
                  : `section-${section.id}`
              }
              className="min-w-0"
            >
              {section.title && <FieldLegend>{section.title}</FieldLegend>}
              {section.description && (
                <FieldDescription>{section.description}</FieldDescription>
              )}
              <FieldGroup
                className={
                  spec.columns === 2
                    ? "grid grid-cols-1 sm:grid-cols-2"
                    : undefined
                }
              >
                {fields.map((field) => (
                  <FormField
                    key={field.name}
                    field={field}
                    prefix={prefix}
                    disabled={pending}
                    allowOther={spec.kind === "question"}
                    value={answers[field.name]}
                    onChange={(value) =>
                      setAnswers((previous) => ({
                        ...previous,
                        [field.name]: value,
                      }))
                    }
                  />
                ))}
              </FieldGroup>
            </FieldSet>
          );
        })}
        {error ? <FieldError>{messageOf(error)}</FieldError> : null}
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="ghost"
            disabled={pending}
            onClick={onCancel}
          >
            {spec.cancelLabel ?? "Cancel"}
          </Button>
          <Button type="submit" disabled={pending}>
            {pending ? "Submitting…" : (spec.submitLabel ?? "Submit")}
          </Button>
        </div>
      </FieldSet>
    </form>
  );
}
