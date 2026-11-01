/** Compiled inline UI (ADR 0038), as `rushdino_common::inline_ui` serializes it. */
export type UiValue =
  null | boolean | number | string | UiValue[] | { [key: string]: UiValue };

export type UiExpr =
  | { op: "lit"; value: UiValue }
  | { op: "array"; items: UiExpr[] }
  | { op: "object"; entries: { key: string; value: UiExpr }[] }
  | { op: "name"; name: string }
  | { op: "member"; object: UiExpr; property: string }
  | { op: "index"; object: UiExpr; index: UiExpr }
  | { op: "unary"; operator: string; argument: UiExpr }
  | { op: "binary"; operator: string; left: UiExpr; right: UiExpr }
  | { op: "cond"; test: UiExpr; then: UiExpr; otherwise: UiExpr }
  | { op: "call"; function: string; args: UiExpr[] };

export type UiNode =
  | {
      kind: "element";
      component: string;
      props?: Record<string, UiExpr>;
      children?: UiNode[];
    }
  | { kind: "text"; parts: UiExpr[] };

export type UiBlock = {
  version: number;
  nodes: UiNode[];
  fallbackText: string;
};

export type Scope = Record<string, UiValue>;
