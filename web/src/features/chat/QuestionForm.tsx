import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ErrorNotice } from "../../components/AsyncContent";
import { chatApi, chatKeys } from "./api";
import type { InputField, InputRequest } from "./api";

function QuestionField({ field }: { field: InputField }) {
  const common = {
    name: field.name,
    required: field.required,
    placeholder: field.placeholder,
  };
  const value = field.defaultValue;
  let control;
  if (field.type === "boolean")
    control = (
      <input
        type="checkbox"
        name={field.name}
        defaultChecked={value === true}
      />
    );
  else if (field.type === "select" || field.type === "multiselect")
    control = (
      <select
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
        {field.type === "select" ? <option value="">Choose…</option> : null}
        {field.options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
    );
  else if (field.type === "textarea")
    control = (
      <textarea
        {...common}
        defaultValue={typeof value === "string" ? value : ""}
        minLength={field.minLength}
        maxLength={field.maxLength}
        rows={3}
      />
    );
  else
    control = (
      <input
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
    <label
      className={field.type === "boolean" ? "field checkbox-field" : "field"}
    >
      <span>{field.label}</span>
      {control}
      {field.description ? <small>{field.description}</small> : null}
    </label>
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
    <form
      className="question-form"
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
      <h2>{spec.title}</h2>
      {spec.description ? <p>{spec.description}</p> : null}
      <fieldset disabled={mutation.isPending}>
        {spec.fields.map((field) => (
          <QuestionField key={field.name} field={field} />
        ))}
        <ErrorNotice error={mutation.error} />
        <div className="actions">
          <button type="button" onClick={() => mutation.mutate(undefined)}>
            {spec.cancelLabel ?? "Cancel"}
          </button>
          <button className="primary" type="submit">
            {mutation.isPending
              ? "Submitting…"
              : (spec.submitLabel ?? "Submit")}
          </button>
        </div>
      </fieldset>
    </form>
  );
}
