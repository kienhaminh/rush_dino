// Mirrors `crates/common/src/inline_ui/eval.rs`; `parity_cases.json` holds both to the same answers.
import type { Scope, UiExpr, UiNode, UiValue } from "./types";

type UiObject = { [key: string]: UiValue };

const isObject = (value: UiValue | undefined): value is UiObject =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const num = (value: UiValue | undefined) =>
  typeof value === "number" ? value : null;

/** Non-finite results have no JSON form, so they read as null like on the server. */
const toNumber = (value: number): UiValue =>
  Number.isFinite(value) ? value + 0 : null;

export function truthy(value: UiValue): boolean {
  if (value === null) return false;
  if (typeof value === "boolean") return value;
  if (typeof value === "number") return value !== 0;
  if (typeof value === "string") return value !== "";
  return true;
}

export function displayString(value: UiValue | undefined): string {
  if (value === null || value === undefined) return "";
  if (typeof value === "number") return String(value + 0);
  if (typeof value === "string") return value;
  if (typeof value === "boolean") return String(value);
  if (Array.isArray(value)) return value.map(displayString).join(", ");
  return JSON.stringify(sortKeys(value));
}

function sortKeys(value: UiValue | undefined): UiValue {
  if (value === undefined) return null;
  if (Array.isArray(value)) return value.map(sortKeys);
  if (!isObject(value)) return value;
  return Object.fromEntries(
    Object.keys(value)
      .sort()
      .map((key) => [key, sortKeys(value[key])]),
  );
}

function equal(left: UiValue | undefined, right: UiValue | undefined): boolean {
  if (Array.isArray(left) && Array.isArray(right))
    return (
      left.length === right.length && left.every((x, i) => equal(x, right[i]))
    );
  if (isObject(left) && isObject(right)) {
    const keys = Object.keys(left);
    return (
      keys.length === Object.keys(right).length &&
      keys.every(
        (key) => Object.hasOwn(right, key) && equal(left[key], right[key]),
      )
    );
  }
  return (left ?? null) === (right ?? null);
}

/** Rounds half away from zero to `digits` decimals. */
function roundTo(value: number, digits: number) {
  const factor = 10 ** digits;
  return (
    (Math.floor(Math.abs(value) * factor + 0.5) / factor) * Math.sign(value)
  );
}

const digitsArg = (args: UiValue[], index: number, fallback: number) => {
  const digits = num(args[index]);
  return digits === null
    ? fallback
    : Math.trunc(Math.min(10, Math.max(0, digits)));
};

function fixedString(
  value: number,
  digits: number,
  grouped: boolean,
  trim: boolean,
) {
  const rounded = roundTo(value, digits);
  const [integer = "", fraction = ""] = Math.abs(rounded)
    .toFixed(digits)
    .split(".");
  const whole = grouped ? integer.replace(/\B(?=(\d{3})+$)/g, ",") : integer;
  const decimals = trim ? fraction.replace(/0+$/, "") : fraction;
  const sign = rounded < 0 ? "-" : "";
  return decimals ? `${sign}${whole}.${decimals}` : `${sign}${whole}`;
}

const numbers = (args: UiValue[]) =>
  (args.length === 1 && Array.isArray(args[0]) ? args[0] : args).filter(
    (value): value is number => typeof value === "number",
  );

function column(args: UiValue[]) {
  const [items, key] = args;
  if (!Array.isArray(items)) return [];
  return items
    .map((item) =>
      typeof key === "string" ? (isObject(item) ? item[key] : undefined) : item,
    )
    .filter((value): value is number => typeof value === "number");
}

function call(name: string, args: UiValue[]): UiValue {
  const first = num(args[0]);
  const unary = (f: (n: number) => UiValue) =>
    first === null ? null : f(first);
  switch (name) {
    case "round":
      return unary((n) => toNumber(roundTo(n, digitsArg(args, 1, 0))));
    case "floor":
      return unary((n) => toNumber(Math.floor(n)));
    case "ceil":
      return unary((n) => toNumber(Math.ceil(n)));
    case "abs":
      return unary((n) => toNumber(Math.abs(n)));
    case "min":
    case "max": {
      const values = numbers(args);
      return values.length ? toNumber(Math[name](...values)) : null;
    }
    case "sum":
      return toNumber(column(args).reduce((a, b) => a + b, 0));
    case "avg": {
      const values = column(args);
      return values.length
        ? toNumber(values.reduce((a, b) => a + b, 0) / values.length)
        : null;
    }
    case "len": {
      const [value] = args;
      if (Array.isArray(value)) return value.length;
      if (typeof value === "string") return [...value].length;
      if (isObject(value)) return Object.keys(value).length;
      return 0;
    }
    case "format":
      if (first === null) return displayString(args[0]);
      return num(args[1]) === null
        ? fixedString(first, 2, true, true)
        : fixedString(first, digitsArg(args, 1, 0), true, false);
    case "fixed":
      return unary((n) => fixedString(n, digitsArg(args, 1, 0), false, false));
    case "percent":
      return unary(
        (n) => `${fixedString(n * 100, digitsArg(args, 1, 0), true, false)}%`,
      );
    case "join": {
      const [items, separator] = args;
      return Array.isArray(items)
        ? items
            .map(displayString)
            .join(typeof separator === "string" ? separator : ", ")
        : displayString(items);
    }
    case "includes": {
      const [haystack, needle] = args;
      if (args.length < 2) return false;
      if (Array.isArray(haystack))
        return haystack.some((item) => equal(item, needle));
      if (typeof haystack === "string")
        return haystack.includes(displayString(needle));
      return false;
    }
    case "str":
      return displayString(args[0]);
    default:
      return null;
  }
}

function binary(operator: string, left: UiValue, right: UiValue): UiValue {
  const a = num(left);
  const b = num(right);
  const both = a !== null && b !== null;
  switch (operator) {
    case "+":
      if (typeof left === "string" || typeof right === "string")
        return displayString(left) + displayString(right);
      return both ? toNumber(a + b) : null;
    case "-":
      return both ? toNumber(a - b) : null;
    case "*":
      return both ? toNumber(a * b) : null;
    case "/":
      return both && b !== 0 ? toNumber(a / b) : null;
    case "%":
      return both && b !== 0 ? toNumber(a % b) : null;
    case "==":
      return equal(left, right);
    case "!=":
      return !equal(left, right);
    case "<":
    case "<=":
    case ">":
    case ">=": {
      let order: number | null = null;
      if (typeof left === "string" && typeof right === "string")
        order = left < right ? -1 : left > right ? 1 : 0;
      else if (both) order = Math.sign(a - b);
      if (order === null || Number.isNaN(order)) return false;
      if (operator === "<") return order < 0;
      if (operator === "<=") return order <= 0;
      if (operator === ">") return order > 0;
      return order >= 0;
    }
    default:
      return null;
  }
}

export function evaluate(expr: UiExpr, scope: Scope): UiValue {
  switch (expr.op) {
    case "lit":
      return expr.value;
    case "array":
      return expr.items.map((item) => evaluate(item, scope));
    case "object":
      return Object.fromEntries(
        expr.entries.map(({ key, value }) => [key, evaluate(value, scope)]),
      );
    case "name":
      return Object.hasOwn(scope, expr.name)
        ? (scope[expr.name] ?? null)
        : null;
    case "member": {
      const object = evaluate(expr.object, scope);
      if (isObject(object))
        return Object.hasOwn(object, expr.property)
          ? (object[expr.property] ?? null)
          : null;
      if (expr.property === "length") {
        if (Array.isArray(object)) return object.length;
        if (typeof object === "string") return [...object].length;
      }
      return null;
    }
    case "index": {
      const index = evaluate(expr.index, scope);
      const object = evaluate(expr.object, scope);
      if (Array.isArray(object))
        return typeof index === "number" &&
          Number.isInteger(index) &&
          index >= 0
          ? (object[index] ?? null)
          : null;
      if (isObject(object)) {
        const key = displayString(index);
        return Object.hasOwn(object, key) ? (object[key] ?? null) : null;
      }
      return null;
    }
    case "unary": {
      const value = evaluate(expr.argument, scope);
      if (expr.operator === "!") return !truthy(value);
      if (expr.operator === "-") {
        const n = num(value);
        return n === null ? null : toNumber(-n);
      }
      return null;
    }
    case "binary": {
      const left = evaluate(expr.left, scope);
      if (expr.operator === "&&")
        return truthy(left) ? evaluate(expr.right, scope) : left;
      if (expr.operator === "||")
        return truthy(left) ? left : evaluate(expr.right, scope);
      return binary(expr.operator, left, evaluate(expr.right, scope));
    }
    case "cond":
      return truthy(evaluate(expr.test, scope))
        ? evaluate(expr.then, scope)
        : evaluate(expr.otherwise, scope);
    case "call":
      return call(
        expr.function,
        expr.args.map((arg) => evaluate(arg, scope)),
      );
  }
}

/** The name a `State`, `Let` or input's `bind` declares, when it is a literal string. */
export function literalName(expr: UiExpr | undefined) {
  return expr?.op === "lit" && typeof expr.value === "string"
    ? expr.value
    : null;
}

/**
 * `State` and `Let` across every block of a message, in document order. A `State` the
 * reader has edited takes its edited value; each `Let` recomputes from what precedes it.
 */
export function declare(blocks: UiNode[][], edited: Scope): Scope {
  const scope: Scope = {};
  const visit = (nodes: UiNode[]) => {
    for (const node of nodes) {
      if (node.kind !== "element") continue;
      const name = literalName(node.props?.name);
      if (name && (node.component === "State" || node.component === "Let")) {
        const value = node.props?.value;
        scope[name] =
          node.component === "State" && Object.hasOwn(edited, name)
            ? (edited[name] ?? null)
            : value
              ? evaluate(value, scope)
              : null;
      }
      visit(node.children ?? []);
    }
  };
  blocks.forEach(visit);
  return scope;
}
