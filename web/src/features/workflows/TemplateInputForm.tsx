import type { ReactNode } from "react";
import { cn } from "cn";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
  FieldLegend,
  FieldSet,
} from "@/components/ui/field";
import { Checkbox } from "@/components/ui/checkbox";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";

import {
  addButtonId,
  cloneValue,
  controlId,
  createTemplateValue,
  isConfirmation,
  isRecord,
  pathLabel,
  type TemplateInputForm,
  type TemplateInputNode,
  type TemplatePath,
} from "./template-input-model";

export function TemplateInputFields({
  form,
  values,
  invalidControlId,
  onChange,
}: {
  form: TemplateInputForm;
  values: Record<string, unknown>;
  invalidControlId?: string | null;
  onChange: (path: TemplatePath, value: unknown) => void;
}) {
  if (!form.fields.length) {
    return (
      <p className="workflow-muted">
        This template has no defined inputs. It will use its saved defaults.
      </p>
    );
  }

  return (
    <FieldGroup className="min-w-0 max-w-full">
      {form.fields.map((field) =>
        renderNode(
          field,
          [field.key],
          [field.label],
          values[field.key],
          onChange,
          invalidControlId,
        ),
      )}
    </FieldGroup>
  );
}

function includeFieldLabel(labels: string[], fieldLabel: string): ReactNode {
  const parentPath =
    labels.length > 1 ? `${pathLabel(labels.slice(0, -1))} / ` : "";
  return (
    <>
      Include{" "}
      {parentPath ? <span className="sr-only">{parentPath}</span> : null}
      {fieldLabel}
    </>
  );
}

function renderNode(
  node: TemplateInputNode,
  dataPath: TemplatePath,
  labels: string[],
  value: unknown,
  onChange: (path: TemplatePath, value: unknown) => void,
  invalidControlId?: string | null,
  itemRow = false,
): ReactNode {
  const id = controlId(dataPath);
  const fullLabel = pathLabel(labels);
  const errorDescriptionId =
    invalidControlId === id ? "workflow-template-input-error" : undefined;

  if (node.kind === "unsupported")
    return (
      <Field key={id} density="compact">
        <FieldLabel>{node.label}</FieldLabel>
        <p className="workflow-template-field-unsupported">
          This field uses a schema this form cannot collect.
        </p>
      </Field>
    );

  if (node.kind === "object") {
    const objectValue = isRecord(value) ? value : {};
    const included = value !== undefined;
    const nullValue = value === null;
    const groupTitle = itemRow ? labels.at(-1)! : node.label;
    const fieldsetId = `workflow-template-group-${encodeURIComponent(JSON.stringify(dataPath))}`;
    return (
      <FieldSet
        key={id}
        id={id}
        tabIndex={-1}
        data-invalid={
          invalidControlId === id || invalidControlId === addButtonId(dataPath)
        }
        variant={itemRow ? "nested" : "section"}
        className="min-w-0 max-w-full"
        aria-labelledby={`${fieldsetId}-legend`}
        aria-describedby={errorDescriptionId}
      >
        <FieldLegend
          id={`${fieldsetId}-legend`}
          variant="label"
          className={cn("max-w-full break-words", itemRow && "sr-only")}
        >
          {groupTitle}
          {node.required && !itemRow ? (
            <span className="workflow-template-required"> · required</span>
          ) : null}
        </FieldLegend>
        {node.description ? (
          <FieldDescription>{node.description}</FieldDescription>
        ) : null}
        {!node.required && !itemRow ? (
          <Field
            orientation="horizontal"
            density="compact"
            className="min-w-0 items-center"
          >
            <Checkbox
              id={`${id}-include`}
              aria-label={`Include ${fullLabel}`}
              aria-describedby={errorDescriptionId}
              checked={included}
              onCheckedChange={(checked) =>
                onChange(
                  dataPath,
                  checked ? createTemplateValue(node, true) : undefined,
                )
              }
            />
            <FieldLabel htmlFor={`${id}-include`}>
              {includeFieldLabel(labels, node.label)}
            </FieldLabel>
          </Field>
        ) : null}
        {node.allowsNull && !node.constant && included ? (
          <Field
            orientation="horizontal"
            density="compact"
            className="min-w-0 items-center"
          >
            <Checkbox
              id={`${id}-null`}
              aria-label={`Set ${fullLabel} to no value`}
              aria-describedby={errorDescriptionId}
              checked={nullValue}
              onCheckedChange={(checked) =>
                onChange(
                  dataPath,
                  checked ? null : createTemplateValue(node, true, true),
                )
              }
            />
            <FieldLabel htmlFor={`${id}-null`}>Set to no value</FieldLabel>
          </Field>
        ) : null}
        {included && !nullValue ? (
          <FieldGroup spacing="compact" className="min-w-0 max-w-full">
            {node.fields.map((field) =>
              renderNode(
                field,
                [...dataPath, field.key],
                [...labels, field.label],
                objectValue[field.key],
                onChange,
                invalidControlId,
              ),
            )}
          </FieldGroup>
        ) : null}
      </FieldSet>
    );
  }

  if (node.kind === "array") {
    const arrayValue = Array.isArray(value) ? value : [];
    const included = value !== undefined;
    const nullValue = value === null;
    const groupTitle = itemRow ? labels.at(-1)! : node.label;
    const fieldsetId = `workflow-template-group-${encodeURIComponent(JSON.stringify(dataPath))}`;
    const minimum =
      typeof node.schema.minItems === "number" ? node.schema.minItems : 0;
    const maximum =
      typeof node.schema.maxItems === "number"
        ? node.schema.maxItems
        : undefined;
    const canRemove = arrayValue.length > minimum;
    const canAdd = maximum === undefined || arrayValue.length < maximum;
    const arrayLimitSummary = [
      minimum > 0 ? `At least ${minimum}` : null,
      maximum !== undefined ? `Up to ${maximum}` : null,
    ]
      .filter((limit): limit is string => limit !== null)
      .join(" · ");
    const arraySummary = `${arrayValue.length} ${arrayValue.length === 1 ? "item" : "items"}${arrayLimitSummary ? ` · ${arrayLimitSummary}` : ""}`;
    return (
      <FieldSet
        key={id}
        id={id}
        tabIndex={-1}
        data-invalid={
          invalidControlId === id || invalidControlId === addButtonId(dataPath)
        }
        variant={itemRow ? "nested" : "section"}
        className="min-w-0 max-w-full"
        aria-labelledby={`${fieldsetId}-legend`}
        aria-describedby={errorDescriptionId}
      >
        <FieldLegend
          id={`${fieldsetId}-legend`}
          variant="label"
          className={cn("max-w-full break-words", itemRow && "sr-only")}
        >
          {groupTitle}
          {node.required && !itemRow ? (
            <span className="workflow-template-required"> · required</span>
          ) : null}
        </FieldLegend>
        {node.description ? (
          <FieldDescription>{node.description}</FieldDescription>
        ) : null}
        {included && !nullValue ? (
          <p className="workflow-template-array-summary" aria-live="polite">
            {arraySummary}
          </p>
        ) : null}
        {!node.required && !itemRow ? (
          <Field
            orientation="horizontal"
            density="compact"
            className="min-w-0 items-center"
          >
            <Checkbox
              id={`${id}-include`}
              aria-label={`Include ${fullLabel}`}
              aria-describedby={errorDescriptionId}
              checked={included}
              onCheckedChange={(checked) =>
                onChange(
                  dataPath,
                  checked ? createTemplateValue(node, true) : undefined,
                )
              }
            />
            <FieldLabel htmlFor={`${id}-include`}>
              {includeFieldLabel(labels, node.label)}
            </FieldLabel>
          </Field>
        ) : null}
        {node.allowsNull && !node.constant && included ? (
          <Field
            orientation="horizontal"
            density="compact"
            className="min-w-0 items-center"
          >
            <Checkbox
              id={`${id}-null`}
              aria-label={`Set ${fullLabel} to no value`}
              aria-describedby={errorDescriptionId}
              checked={nullValue}
              onCheckedChange={(checked) =>
                onChange(
                  dataPath,
                  checked ? null : createTemplateValue(node, true, true),
                )
              }
            />
            <FieldLabel htmlFor={`${id}-null`}>Set to no value</FieldLabel>
          </Field>
        ) : null}
        {included && !nullValue ? (
          <FieldGroup spacing="comfortable" className="min-w-0 max-w-full">
            {arrayValue.map((item, index) => {
              const itemLabel = `Item ${index + 1}`;
              const itemPath = [...dataPath, index];
              const itemLabels = [...labels, itemLabel];
              return (
                <div
                  className="workflow-template-array-row"
                  key={JSON.stringify(itemPath)}
                >
                  <div className="workflow-template-item-header">
                    <span className="workflow-template-item-title">
                      {itemLabel}
                    </span>
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      className="shrink-0"
                      aria-label={`Remove ${pathLabel(itemLabels)}`}
                      disabled={!canRemove}
                      onClick={() =>
                        onChange(
                          dataPath,
                          arrayValue.filter(
                            (_, itemIndex) => itemIndex !== index,
                          ),
                        )
                      }
                    >
                      Remove item
                    </Button>
                  </div>
                  {node.item
                    ? renderNode(
                        node.item,
                        itemPath,
                        itemLabels,
                        item,
                        onChange,
                        invalidControlId,
                        true,
                      )
                    : null}
                </div>
              );
            })}
            <Button
              type="button"
              size="sm"
              variant="outline"
              className="self-start"
              id={addButtonId(dataPath)}
              aria-label={`Add item to ${fullLabel}`}
              aria-describedby={
                invalidControlId === addButtonId(dataPath)
                  ? `${fieldsetId}-error`
                  : undefined
              }
              disabled={!canAdd || !node.item}
              onClick={() =>
                onChange(dataPath, [
                  ...arrayValue,
                  node.item ? createTemplateValue(node.item, true) : undefined,
                ])
              }
            >
              Add item
            </Button>
          </FieldGroup>
        ) : null}
        {invalidControlId === addButtonId(dataPath) ? (
          <span
            id={`${fieldsetId}-error`}
            className="workflow-template-error-anchor"
            tabIndex={-1}
          >
            {minimum > arrayValue.length
              ? `Add at least ${minimum} ${minimum === 1 ? "item" : "items"}.`
              : null}
          </span>
        ) : null}
      </FieldSet>
    );
  }

  if (isConfirmation(node)) {
    return (
      <Field
        key={id}
        density="compact"
        orientation="horizontal"
        data-invalid={invalidControlId === id}
        className="min-w-0 items-center"
      >
        <Checkbox
          id={id}
          aria-label={fullLabel}
          aria-invalid={invalidControlId === id || undefined}
          aria-describedby={errorDescriptionId}
          checked={value === true}
          onCheckedChange={(checked) =>
            onChange(dataPath, checked ? true : undefined)
          }
        />
        <FieldLabel htmlFor={id}>
          {itemRow ? fullLabel : node.label}
          {node.required ? (
            <span className="workflow-template-required"> · required</span>
          ) : null}
        </FieldLabel>
        {node.description ? (
          <FieldDescription>{node.description}</FieldDescription>
        ) : null}
      </Field>
    );
  }

  if (node.constant) {
    const constantValue = node.schema.const;
    const renderedConstant =
      constantValue === null
        ? "No value"
        : typeof constantValue === "boolean"
          ? constantValue
            ? "Yes"
            : "No"
          : String(constantValue);
    return (
      <Field key={id} density="compact" data-invalid={invalidControlId === id}>
        {itemRow ? null : (
          <FieldLabel htmlFor={id}>
            {node.label}
            {node.required ? (
              <span className="workflow-template-required"> · required</span>
            ) : null}
          </FieldLabel>
        )}
        {!node.required && value === undefined ? (
          <Field
            orientation="horizontal"
            density="compact"
            className="min-w-0 items-center"
          >
            <Checkbox
              id={`${id}-include`}
              aria-label={`Include ${fullLabel}`}
              aria-describedby={errorDescriptionId}
              checked={false}
              onCheckedChange={(checked) =>
                onChange(
                  dataPath,
                  checked ? cloneValue(constantValue) : undefined,
                )
              }
            />
            <FieldLabel htmlFor={`${id}-include`}>
              {includeFieldLabel(labels, node.label)}
            </FieldLabel>
          </Field>
        ) : (
          <span
            id={id}
            aria-label={fullLabel}
            className="workflow-template-constant"
          >
            {itemRow ? "" : `${node.label}: `}
            {renderedConstant}
          </span>
        )}
        {node.description ? (
          <FieldDescription>{node.description}</FieldDescription>
        ) : null}
      </Field>
    );
  }

  if (node.kind === "null") {
    return (
      <Field key={id} density="compact" data-invalid={invalidControlId === id}>
        <FieldLabel
          htmlFor={`${id}-include`}
          className={itemRow ? "sr-only" : undefined}
        >
          {itemRow ? labels.at(-1) : node.label}
          {node.required ? (
            <span className="workflow-template-required"> · required</span>
          ) : null}
        </FieldLabel>
        {!node.required ? (
          <Field
            orientation="horizontal"
            density="compact"
            className="min-w-0 items-center"
          >
            <Checkbox
              id={`${id}-include`}
              aria-label={`Include ${fullLabel}`}
              aria-describedby={errorDescriptionId}
              checked={value === null}
              onCheckedChange={(checked) =>
                onChange(dataPath, checked ? null : undefined)
              }
            />
            <FieldLabel htmlFor={`${id}-include`}>
              <span className="sr-only">Include {fullLabel}</span>
              <span aria-hidden="true">Include no value</span>
            </FieldLabel>
          </Field>
        ) : (
          <span aria-label={fullLabel} className="workflow-template-constant">
            No value
          </span>
        )}
        {node.description ? (
          <FieldDescription>{node.description}</FieldDescription>
        ) : null}
      </Field>
    );
  }

  const nullableControl =
    node.allowsNull && !node.choices.length && !node.constant;
  const nullableValue = value === null;
  const fieldLabel = itemRow ? labels.at(-1) : node.label;
  const displayValue =
    value === undefined || value === null ? "" : String(value);

  if (node.kind === "boolean" || node.choices.length > 0) {
    const notProvidedValue = "template:not-provided";
    const noValueValue = "template:no-value";
    const booleanTrueValue = "template:boolean:true";
    const booleanFalseValue = "template:boolean:false";
    const choiceValue = (index: number) => `template:choice:${index}`;
    const choiceItems = node.choices.map((choice, index) => ({
      value: choiceValue(index),
      label:
        node.kind === "boolean"
          ? String(choice)
          : choice === null
            ? "No value"
            : String(choice),
    }));
    const selectItems = [
      ...(!node.required
        ? [{ value: notProvidedValue, label: "Not provided" }]
        : []),
      ...(nullableControl ? [{ value: noValueValue, label: "No value" }] : []),
      ...choiceItems,
      ...(node.kind === "boolean" && !node.choices.length
        ? [
            { value: booleanTrueValue, label: "Yes" },
            { value: booleanFalseValue, label: "No" },
          ]
        : []),
    ];
    const choiceIndex = node.choices.findIndex((choice) =>
      Object.is(choice, value),
    );
    const selectValue = node.choices.length
      ? choiceIndex >= 0
        ? choiceValue(choiceIndex)
        : node.required
          ? null
          : notProvidedValue
      : value === true
        ? booleanTrueValue
        : value === false
          ? booleanFalseValue
          : nullableValue
            ? noValueValue
            : node.required
              ? null
              : notProvidedValue;

    return (
      <Field key={id} density="compact" data-invalid={invalidControlId === id}>
        <FieldLabel htmlFor={id} className={itemRow ? "sr-only" : undefined}>
          {fieldLabel}
          {node.required ? (
            <span className="workflow-template-required"> · required</span>
          ) : null}
        </FieldLabel>
        <Select
          items={selectItems}
          value={selectValue}
          onValueChange={(selected) => {
            if (selected === null) return;
            if (selected === notProvidedValue) {
              onChange(dataPath, undefined);
              return;
            }
            if (selected === noValueValue) {
              onChange(dataPath, null);
              return;
            }
            if (selected.startsWith("template:choice:")) {
              const index = Number(selected.slice("template:choice:".length));
              if (
                Number.isInteger(index) &&
                index >= 0 &&
                index < node.choices.length
              ) {
                onChange(dataPath, node.choices[index]);
              }
              return;
            }
            if (selected === booleanTrueValue) onChange(dataPath, true);
            else if (selected === booleanFalseValue) onChange(dataPath, false);
          }}
          required={node.required}
        >
          <SelectTrigger
            id={id}
            className="w-full max-w-full"
            aria-label={fullLabel}
            aria-invalid={invalidControlId === id || undefined}
            aria-describedby={errorDescriptionId}
          >
            <SelectValue
              placeholder={node.required ? "Select an option" : "Not provided"}
            />
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {selectItems.map((item) => (
                <SelectItem key={item.value} value={item.value}>
                  {item.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
        {node.description ? (
          <FieldDescription>{node.description}</FieldDescription>
        ) : null}
      </Field>
    );
  }

  return (
    <Field key={id} density="compact" data-invalid={invalidControlId === id}>
      <FieldLabel htmlFor={id} className={itemRow ? "sr-only" : undefined}>
        {fieldLabel}
        {node.required ? (
          <span className="workflow-template-required"> · required</span>
        ) : null}
      </FieldLabel>
      <>
        {nullableControl ? (
          <Field
            orientation="horizontal"
            density="compact"
            className="min-w-0 items-center"
          >
            <Checkbox
              id={`${id}-null`}
              aria-label={`Set ${fullLabel} to no value`}
              aria-describedby={errorDescriptionId}
              checked={nullableValue}
              onCheckedChange={(checked) =>
                onChange(dataPath, checked ? null : undefined)
              }
            />
            <FieldLabel htmlFor={`${id}-null`}>Set to no value</FieldLabel>
          </Field>
        ) : null}
        <Input
          id={id}
          aria-label={fullLabel}
          aria-invalid={invalidControlId === id || undefined}
          aria-describedby={errorDescriptionId}
          type={node.kind === "string" ? "text" : "number"}
          step={node.kind === "integer" ? "1" : "any"}
          min={
            typeof node.schema.minimum === "number"
              ? node.schema.minimum
              : undefined
          }
          max={
            typeof node.schema.maximum === "number"
              ? node.schema.maximum
              : undefined
          }
          minLength={
            typeof node.schema.minLength === "number"
              ? node.schema.minLength
              : undefined
          }
          maxLength={
            typeof node.schema.maxLength === "number"
              ? node.schema.maxLength
              : undefined
          }
          required={node.required && !node.allowsNull}
          value={displayValue}
          onChange={(event) => {
            const next = event.currentTarget.value;
            onChange(dataPath, next);
          }}
        />
      </>
      {node.description ? (
        <FieldDescription>{node.description}</FieldDescription>
      ) : null}
    </Field>
  );
}
