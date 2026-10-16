type TemplateSchema = Record<string, unknown>;
type TemplateInputKind =
  | "string"
  | "number"
  | "integer"
  | "boolean"
  | "null"
  | "object"
  | "array"
  | "unsupported";

export type TemplateInputNode = {
  key: string;
  label: string;
  description: string;
  required: boolean;
  kind: TemplateInputKind;
  schema: TemplateSchema;
  choices: unknown[];
  fields: TemplateInputNode[];
  item?: TemplateInputNode;
  allowedTypes: string[];
  allowsNull: boolean;
  constant: boolean;
};

export type TemplateInputForm = {
  fields: TemplateInputNode[];
  unsupported: boolean;
};

export type TemplatePath = Array<string | number>;

type TemplateInputError = { error: string; focusId: string };

export function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === "object" && !Array.isArray(value));
}

function humanizeKey(value: string) {
  return value
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replaceAll(/[_.-]+/g, " ")
    .replace(/^\s+|\s+$/g, "")
    .replace(/^\w/, (character) => character.toUpperCase());
}

function scalarChoice(value: unknown) {
  return (
    value === null ||
    typeof value === "string" ||
    typeof value === "number" ||
    typeof value === "boolean"
  );
}

function schemaNode(
  key: string,
  value: unknown,
  required: boolean,
): TemplateInputNode {
  const schema = isRecord(value) ? value : {};
  const declaredTypes = Array.isArray(schema.type)
    ? schema.type.filter((type): type is string => typeof type === "string")
    : typeof schema.type === "string"
      ? [schema.type]
      : [];
  const allowedTypes = declaredTypes;
  const nonNullTypes = allowedTypes.filter((type) => type !== "null");
  const choices = Array.isArray(schema.enum) ? schema.enum : [];
  const hasEnum = Object.hasOwn(schema, "enum");
  const constant = Object.hasOwn(schema, "const");
  const supportedTypes = new Set([
    "object",
    "array",
    "string",
    "number",
    "integer",
    "boolean",
    "null",
  ]);
  const onlyType =
    nonNullTypes.length === 1
      ? nonNullTypes[0]
      : nonNullTypes.length === 0 && allowedTypes.includes("null")
        ? "null"
        : undefined;
  let kind: TemplateInputKind = onlyType as TemplateInputKind;
  let unsupported =
    !onlyType ||
    allowedTypes.some((type) => !supportedTypes.has(type)) ||
    (Array.isArray(schema.type) && declaredTypes.length !== schema.type.length);

  if (
    hasEnum &&
    (!choices.length || choices.some((choice) => !scalarChoice(choice)))
  )
    unsupported = true;
  if (constant && !scalarChoice(schema.const)) unsupported = true;
  if (
    constant &&
    hasEnum &&
    !choices.some((choice) => Object.is(choice, schema.const))
  )
    unsupported = true;

  if (onlyType === "object") {
    if (schema.properties !== undefined && !isRecord(schema.properties)) {
      unsupported = true;
    }
    const requiredNames = Array.isArray(schema.required)
      ? schema.required.filter(
          (name): name is string => typeof name === "string",
        )
      : [];
    const properties = isRecord(schema.properties) ? schema.properties : {};
    if (requiredNames.some((name) => !Object.hasOwn(properties, name)))
      unsupported = true;
  }

  if (onlyType === "array" && schema.items === undefined) unsupported = true;
  if (
    onlyType === "array" &&
    schema.items !== undefined &&
    !isRecord(schema.items)
  )
    unsupported = true;
  if (
    isRecord(schema.additionalProperties) &&
    Object.keys(schema.additionalProperties).length > 0
  )
    unsupported = true;

  const properties = isRecord(schema.properties) ? schema.properties : {};
  const requiredNames = Array.isArray(schema.required)
    ? schema.required.filter((name): name is string => typeof name === "string")
    : [];
  const fields =
    onlyType === "object"
      ? Object.entries(properties).map(([propertyKey, propertySchema]) =>
          schemaNode(
            propertyKey,
            propertySchema,
            requiredNames.includes(propertyKey),
          ),
        )
      : [];
  const item =
    onlyType === "array" && isRecord(schema.items)
      ? schemaNode("item", schema.items, true)
      : undefined;

  if (
    hasEnum &&
    choices.some((choice) => {
      if (choice === null) return !allowedTypes.includes("null");
      if (kind === "integer")
        return typeof choice !== "number" || !Number.isInteger(choice);
      if (kind === "number") return typeof choice !== "number";
      if (kind === "boolean") return typeof choice !== "boolean";
      if (kind === "string") return typeof choice !== "string";
      return true;
    })
  )
    unsupported = true;

  if (
    fields.some((field) => field.kind === "unsupported") ||
    item?.kind === "unsupported"
  )
    unsupported = true;
  if (
    constant &&
    schema.const !== null &&
    (kind === "object" || kind === "array")
  )
    unsupported = true;
  if (schema.const === null && !allowedTypes.includes("null"))
    unsupported = true;
  if (
    schema.const !== null &&
    constant &&
    !allowedTypes.some((type) => typeMatchesType(schema.const, type))
  )
    unsupported = true;

  if (unsupported) kind = "unsupported";

  return {
    key,
    label: typeof schema.title === "string" ? schema.title : humanizeKey(key),
    description:
      typeof schema.description === "string" ? schema.description : "",
    required,
    kind,
    schema,
    choices,
    fields,
    item,
    allowedTypes,
    allowsNull:
      allowedTypes.includes("null") &&
      (!hasEnum || choices.includes(null)) &&
      (!constant || schema.const === null),
    constant,
  };
}

function typeMatchesType(value: unknown, type: string) {
  if (type === "null") return value === null;
  if (type === "object") return isRecord(value);
  if (type === "array") return Array.isArray(value);
  if (type === "integer")
    return typeof value === "number" && Number.isInteger(value);
  if (type === "number") return typeof value === "number";
  if (type === "boolean") return typeof value === "boolean";
  if (type === "string") return typeof value === "string";
  return false;
}

export function templateInputForm(schemaValue: unknown): TemplateInputForm {
  if (!isRecord(schemaValue) || schemaValue.type !== "object")
    return { fields: [], unsupported: true };

  const properties = schemaValue.properties;
  if (properties !== undefined && !isRecord(properties))
    return { fields: [], unsupported: true };

  const required = Array.isArray(schemaValue.required)
    ? schemaValue.required.filter(
        (item): item is string => typeof item === "string",
      )
    : [];
  const propertyEntries = Object.entries(
    isRecord(properties) ? properties : {},
  );
  const propertyNames = new Set(propertyEntries.map(([key]) => key));
  const fields = propertyEntries.map(([key, value]) =>
    schemaNode(key, value, required.includes(key)),
  );

  return {
    fields,
    unsupported:
      fields.some((field) => field.kind === "unsupported") ||
      required.some((key) => !propertyNames.has(key)),
  };
}

export function cloneValue<T>(value: T): T {
  if (value && typeof value === "object") return structuredClone(value);
  return value;
}

/** A `const: true` boolean records a user decision, so it is never pre-filled. */
export function isConfirmation(node: TemplateInputNode) {
  return node.constant && node.schema.const === true;
}

export function createTemplateValue(
  node: TemplateInputNode,
  required: boolean,
  preferNonNull = false,
): unknown {
  if (isConfirmation(node)) return undefined;
  if (
    Object.hasOwn(node.schema, "default") &&
    !(preferNonNull && node.schema.default === null)
  )
    return initializeNodeValue(node, node.schema.default);
  if (node.constant) return cloneValue(node.schema.const);
  if (!required) return undefined;
  if (node.choices.length) return node.choices[0];
  if (node.kind === "boolean") return false;
  if (node.kind === "null") return null;
  if (node.kind === "object") return initializeObjectValue({}, node.fields);
  if (node.kind === "array") {
    const minimum = positiveInteger(node.schema.minItems);
    return Array.from({ length: minimum }, () =>
      node.item ? createTemplateValue(node.item, true) : undefined,
    );
  }
  return undefined;
}

function positiveInteger(value: unknown) {
  return typeof value === "number" && Number.isInteger(value) && value > 0
    ? Math.min(value, 100)
    : 0;
}

function initializeNodeValue(node: TemplateInputNode, value: unknown): unknown {
  if (node.kind === "object" && isRecord(value))
    return initializeObjectValue(value, node.fields);
  if (node.kind === "array" && Array.isArray(value) && node.item)
    return value.map((item) => initializeNodeValue(node.item!, item));
  return cloneValue(value);
}

function initializeObjectValue(
  current: Record<string, unknown>,
  fields: TemplateInputNode[],
) {
  const input = { ...current };
  for (const field of fields) {
    if (isConfirmation(field)) {
      delete input[field.key];
      continue;
    }
    if (Object.hasOwn(current, field.key)) {
      input[field.key] = initializeNodeValue(field, current[field.key]);
      continue;
    }
    const value = createTemplateValue(field, field.required);
    if (value !== undefined) input[field.key] = value;
  }
  return input;
}

export function initialTemplateInput(
  graphInput: unknown,
  form: TemplateInputForm,
): Record<string, unknown> {
  return initializeObjectValue(
    isRecord(graphInput) ? graphInput : {},
    form.fields,
  );
}

export function setTemplateInputValue(
  input: Record<string, unknown>,
  path: TemplatePath,
  value: unknown,
): Record<string, unknown> {
  if (!path.length) return input;
  const result = cloneValue(input);
  let current: unknown = result;

  for (let index = 0; index < path.length - 1; index += 1) {
    const key = path[index];
    const nextKey = path[index + 1];
    if (Array.isArray(current) && typeof key === "number") {
      if (current[key] === null || current[key] === undefined)
        current[key] = typeof nextKey === "number" ? [] : {};
      current = current[key];
      continue;
    }
    if (isRecord(current) && typeof key === "string") {
      if (current[key] === null || current[key] === undefined)
        current[key] = typeof nextKey === "number" ? [] : {};
      current = current[key];
    }
  }

  const last = path.at(-1)!;
  if (Array.isArray(current) && typeof last === "number") {
    current[last] = value;
  } else if (isRecord(current) && typeof last === "string") {
    if (value === undefined) delete current[last];
    else current[last] = value;
  }
  return result;
}

export function pathLabel(path: string[]) {
  return path.join(" / ");
}

function pathId(path: TemplatePath) {
  return `workflow-template-input-${encodeURIComponent(JSON.stringify(path))}`;
}

export function controlId(path: TemplatePath) {
  return path.length === 1 && typeof path[0] === "string"
    ? `workflow-template-input-${path[0]}`
    : pathId(path);
}

export function addButtonId(path: TemplatePath) {
  return `workflow-template-add-${encodeURIComponent(JSON.stringify(path))}`;
}

function validationError(
  path: string[],
  focusId: string,
  message: string,
): TemplateInputError {
  return { error: `${pathLabel(path)}: ${message}`, focusId };
}

function collectNodeValue(
  node: TemplateInputNode,
  value: unknown,
  dataPath: TemplatePath,
  labels: string[],
): { value?: unknown; error?: TemplateInputError; include: boolean } {
  const id = controlId(dataPath);
  if (node.kind === "unsupported")
    return {
      include: false,
      error: validationError(
        labels,
        id,
        "uses an input type this form cannot collect.",
      ),
    };

  if (value === undefined) {
    return node.required
      ? {
          include: false,
          error: validationError(
            labels,
            id,
            isConfirmation(node) ? "must be confirmed." : "is required.",
          ),
        }
      : { include: false };
  }

  if (value === null && node.allowsNull) {
    if (node.constant && node.schema.const !== null)
      return {
        include: false,
        error: validationError(labels, id, "must use the saved value."),
      };
    if (node.choices.length && !node.choices.includes(null))
      return {
        include: false,
        error: validationError(labels, id, "must match one of the choices."),
      };
    return { value: null, include: true };
  }

  if (node.constant && !Object.is(value, node.schema.const))
    return {
      include: false,
      error: validationError(labels, id, "must use the saved value."),
    };
  if (
    node.choices.length &&
    !node.choices.some((choice) => Object.is(choice, value))
  )
    return {
      include: false,
      error: validationError(labels, id, "choose one of the listed options."),
    };

  if (node.kind === "object") {
    if (!isRecord(value))
      return {
        include: false,
        error: validationError(labels, id, "needs an object value."),
      };
    const result: Record<string, unknown> = { ...value };
    for (const child of node.fields) {
      const childPath = [...dataPath, child.key];
      const childValue = Object.hasOwn(value, child.key)
        ? value[child.key]
        : undefined;
      const collected = collectNodeValue(child, childValue, childPath, [
        ...labels,
        child.label,
      ]);
      delete result[child.key];
      if (collected.error) return { include: false, error: collected.error };
      if (collected.include) result[child.key] = collected.value;
    }
    const minimum = node.schema.minProperties;
    if (typeof minimum === "number" && Object.keys(result).length < minimum)
      return {
        include: false,
        error: validationError(
          labels,
          id,
          `needs at least ${minimum} included ${minimum === 1 ? "field" : "fields"}.`,
        ),
      };
    const maximum = node.schema.maxProperties;
    if (typeof maximum === "number" && Object.keys(result).length > maximum)
      return {
        include: false,
        error: validationError(
          labels,
          id,
          `allows ${maximum} ${maximum === 1 ? "field" : "fields"} or fewer.`,
        ),
      };
    return { value: result, include: true };
  }

  if (node.kind === "array") {
    if (!Array.isArray(value) || !node.item)
      return {
        include: false,
        error: validationError(labels, id, "needs a list of items."),
      };
    const minimum =
      typeof node.schema.minItems === "number" ? node.schema.minItems : 0;
    if (value.length < minimum)
      return {
        include: false,
        error: validationError(
          labels,
          addButtonId(dataPath),
          `needs at least ${minimum} ${minimum === 1 ? "item" : "items"}.`,
        ),
      };
    const maximum =
      typeof node.schema.maxItems === "number"
        ? node.schema.maxItems
        : undefined;
    if (maximum !== undefined && value.length > maximum)
      return {
        include: false,
        error: validationError(
          labels,
          addButtonId(dataPath),
          `allows ${maximum} items or fewer.`,
        ),
      };
    const result: unknown[] = [];
    for (const [index, itemValue] of value.entries()) {
      const itemLabel = `Item ${index + 1}`;
      const collected = collectNodeValue(
        node.item,
        itemValue,
        [...dataPath, index],
        [...labels, itemLabel],
      );
      if (collected.error) return { include: false, error: collected.error };
      result.push(collected.value);
    }
    return { value: result, include: true };
  }

  if (node.kind === "null") {
    if (value !== null)
      return {
        include: false,
        error: validationError(labels, id, "must be no value."),
      };
    return { value: null, include: true };
  }

  if (node.kind === "string") {
    if (typeof value !== "string")
      return {
        include: false,
        error: validationError(labels, id, "needs text."),
      };
    if (value.length === 0)
      return node.required
        ? {
            include: false,
            error: validationError(labels, id, "is required."),
          }
        : { include: false };
    const length = Array.from(value).length;
    if (
      typeof node.schema.minLength === "number" &&
      length < node.schema.minLength
    )
      return {
        include: false,
        error: validationError(
          labels,
          id,
          `needs at least ${node.schema.minLength} ${node.schema.minLength === 1 ? "character" : "characters"}.`,
        ),
      };
    if (
      typeof node.schema.maxLength === "number" &&
      length > node.schema.maxLength
    )
      return {
        include: false,
        error: validationError(
          labels,
          id,
          `allows ${node.schema.maxLength} characters or fewer.`,
        ),
      };
    return { value, include: true };
  }

  if (node.kind === "number" || node.kind === "integer") {
    if (value === "" || value === undefined)
      return node.required
        ? {
            include: false,
            error: validationError(labels, id, "is required."),
          }
        : { include: false };
    const number = typeof value === "number" ? value : Number(value);
    if (
      !Number.isFinite(number) ||
      (node.kind === "integer" && !Number.isInteger(number))
    )
      return {
        include: false,
        error: validationError(labels, id, `needs a valid ${node.kind}.`),
      };
    if (typeof node.schema.minimum === "number" && number < node.schema.minimum)
      return {
        include: false,
        error: validationError(
          labels,
          id,
          `must be at least ${node.schema.minimum}.`,
        ),
      };
    if (typeof node.schema.maximum === "number" && number > node.schema.maximum)
      return {
        include: false,
        error: validationError(
          labels,
          id,
          `must be ${node.schema.maximum} or less.`,
        ),
      };
    return { value: number, include: true };
  }

  if (node.kind === "boolean") {
    if (typeof value !== "boolean")
      return {
        include: false,
        error: validationError(labels, id, "choose yes or no."),
      };
    return { value, include: true };
  }

  return { value, include: true };
}

export function collectTemplateInput(
  form: TemplateInputForm,
  values: Record<string, unknown>,
): { input?: Record<string, unknown>; error?: string; focusId?: string } {
  const input: Record<string, unknown> = { ...values };
  for (const field of form.fields) {
    const collected = collectNodeValue(
      field,
      values[field.key],
      [field.key],
      [field.label],
    );
    delete input[field.key];
    if (collected.error)
      return {
        error: collected.error.error,
        focusId: collected.error.focusId,
      };
    if (collected.include) input[field.key] = collected.value;
  }
  return { input };
}
