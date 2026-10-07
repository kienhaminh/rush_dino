import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Checkbox } from "@/components/ui/checkbox";
import {
  NativeSelect,
  NativeSelectOption,
} from "@/components/ui/native-select";
import {
  Field,
  FieldLabel,
  FieldDescription,
  FieldGroup,
  FieldSet,
} from "@/components/ui/field";
import {
  Card,
  CardHeader,
  CardTitle,
  CardDescription,
  CardContent,
} from "@/components/ui/card";
import { Badge } from "@/components/ui/badge";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { HelpCircle } from "lucide-react";
import { ErrorNotice } from "../../components/AsyncContent";
import { chatApi, chatKeys } from "./api";
import type { InputField, InputRequest } from "./api";

function QuestionField({
  field,
  prefix,
}: {
  field: InputField;
  prefix: string;
}) {
  const common = {
    id: `${prefix}-${field.name}`,
    name: field.name,
    required: field.required,
    placeholder: field.placeholder,
  };
  const value = field.defaultValue;
  let control;
  if (field.type === "boolean")
    control = (
      <Checkbox
        id={`${prefix}-${field.name}`}
        name={field.name}
        defaultChecked={value === true}
      />
    );
  else if (field.type === "select" || field.type === "multiselect")
    control = (
      <NativeSelect
        className="w-full"
        {...common}
        multiple={field.type === "multiselect"}
        defaultValue={
          typeof value === "string" || Array.isArray(value)
            ? value
            : field.type === "multiselect"
              ? []
              : ""
        }
      >
        {field.type === "select" ? (
          <NativeSelectOption value="">Choose…</NativeSelectOption>
        ) : null}
        {field.options.map((o) => (
          <NativeSelectOption key={o.value} value={o.value}>
            {o.label}
          </NativeSelectOption>
        ))}
      </NativeSelect>
    );
  else if (field.type === "textarea")
    control = (
      <Textarea
        {...common}
        defaultValue={typeof value === "string" ? value : ""}
        minLength={field.minLength}
        maxLength={field.maxLength}
        rows={3}
      />
    );
  else
    control = (
      <Input
        {...common}
        type={field.type === "number" ? "number" : "text"}
        defaultValue={
          typeof value === "string" || typeof value === "number" ? value : ""
        }
        min={field.min}
        max={field.max}
        minLength={field.minLength}
        maxLength={field.maxLength}
      />
    );
  return (
    <Field orientation={field.type === "boolean" ? "horizontal" : "vertical"}>
      <FieldLabel htmlFor={`${prefix}-${field.name}`}>{field.label}</FieldLabel>
      {control}
      {field.description && (
        <FieldDescription>{field.description}</FieldDescription>
      )}
    </Field>
  );
}

export function QuestionForm({ request }: { request: InputRequest }) {
  const client = useQueryClient();
  const { spec } = request.payload;
  const mutation = useMutation({
    mutationFn: (values?: Record<string, unknown>) =>
      chatApi.answer(request.requestId, values),
    onSuccess: () =>
      client.invalidateQueries({ queryKey: chatKeys.conversation }),
  });
  return (
    <Card className="chat-question">
      <form
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          const data = new FormData(event.currentTarget);
          const values: Record<string, unknown> = {};
          for (const field of spec.fields) {
            const value = data.get(field.name);
            values[field.name] =
              field.type === "boolean"
                ? data.has(field.name)
                : field.type === "multiselect"
                  ? data.getAll(field.name)
                  : field.type === "number"
                    ? value === ""
                      ? null
                      : Number(value)
                    : value;
          }
          mutation.mutate(values);
        }}
      >
        <CardHeader>
          <Badge variant="secondary" className="question-label">
            <HelpCircle data-icon="inline-start" />
            Question
          </Badge>
          <CardTitle>{spec.title}</CardTitle>
          {spec.description && (
            <CardDescription>{spec.description}</CardDescription>
          )}
        </CardHeader>
        <CardContent>
          <FieldSet disabled={mutation.isPending}>
            <FieldGroup>
              {spec.fields.map((field) => (
                <QuestionField
                  key={field.name}
                  field={field}
                  prefix={request.requestId}
                />
              ))}
            </FieldGroup>
            <ErrorNotice error={mutation.error} />
            <div className="flex justify-end gap-2">
              <Button
                type="button"
                variant="ghost"
                onClick={() => mutation.mutate(undefined)}
              >
                {spec.cancelLabel ?? "Cancel"}
              </Button>
              <Button type="submit">
                {mutation.isPending
                  ? "Submitting…"
                  : (spec.submitLabel ?? "Submit")}
              </Button>
            </div>
          </FieldSet>
        </CardContent>
      </form>
    </Card>
  );
}
