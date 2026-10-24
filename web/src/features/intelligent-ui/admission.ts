import {
  parseExpression,
  split,
  tokenize,
  type ASTNode,
} from "@openuidev/lang-core";
import {
  isPanelDocument,
  type PanelDocument,
  type PanelEntityType,
} from "./types";

type Token = { t: number; v?: string | number };

const knownComponents = new Set([
  "Text",
  "Metrics",
  "DataTable",
  "BarChart",
  "Checklist",
  "TaskOverview",
  "ProjectOverview",
  "WorkflowStatus",
  "ReviewList",
]);

/** Templates that only make sense for one entity kind. */
const templateEntityTypes: Record<string, PanelEntityType> = {
  TaskOverview: "task",
  ProjectOverview: "project",
  WorkflowStatus: "workflow",
};

export type AdmittedPanel = { panel: PanelDocument; source: string };

function fail(reason: string): never {
  throw new Error(reason);
}

function withoutNewlinesAndEof(tokens: Token[]): Token[] {
  return tokens.filter((token) => token.t !== 0 && token.t !== 13);
}

function sameTokens(left: Token[], right: Token[]): boolean {
  return (
    left.length === right.length &&
    left.every(
      (token, index) =>
        token.t === right[index]?.t && token.v === right[index]?.v,
    )
  );
}

/** Replaces string literals with one marker and removes whitespace outside them. */
function lexicalShape(source: string): string {
  let shape = "";
  for (let index = 0; index < source.length; index++) {
    const character = source[index];
    if (
      character === " " ||
      character === "\t" ||
      character === "\r" ||
      character === "\n"
    )
      continue;
    if (character !== '"' && character !== "'") {
      shape += character;
      continue;
    }
    const quote = character;
    shape += "\u0000";
    let closed = false;
    for (index++; index < source.length; index++) {
      if (source[index] === "\\") {
        index++;
        continue;
      }
      if (source[index] === quote) {
        closed = true;
        break;
      }
    }
    if (!closed) fail("Unterminated string literal");
  }
  return shape;
}

function canonicalExpression(node: ASTNode): string {
  if (node.k === "Str") return JSON.stringify(node.v);
  if (node.k === "Arr")
    return `[${node.els.map(canonicalExpression).join(", ")}]`;
  if (node.k === "Comp")
    return `${node.name}(${node.args.map(canonicalExpression).join(", ")})`;
  return fail(
    "Panel expressions must use only component calls, arrays, and strings",
  );
}

function validateChild(node: ASTNode, panel: PanelDocument): void {
  if (node.k !== "Comp" || !knownComponents.has(node.name))
    fail("Panel contains an unsupported component");
  if (node.name === "Checklist") {
    if (node.args.length !== 0) fail("Checklist takes no arguments");
    return;
  }
  if (node.args.length !== 1 || node.args[0]?.k !== "Str")
    fail(`${node.name} takes one literal string`);
  const value = node.args[0].v;
  if (node.name === "Text") return;
  const binding = panel.dataBindings[value];
  if (!binding) fail(`${node.name} refers to a missing data binding`);
  const entityType = templateEntityTypes[node.name];
  if (entityType && binding.entityType !== entityType)
    fail(`${node.name} needs a ${entityType} binding`);
}

function validateRoot(node: ASTNode, panel: PanelDocument): void {
  if (node.k !== "Comp" || node.name !== "Panel" || node.args.length !== 1)
    fail("The panel must have one root Panel([...]) call");
  const [children] = node.args;
  if (children?.k !== "Arr" || children.els.length > 64)
    fail("Panel children must be a bounded literal array");
  for (const child of children.els) validateChild(child, panel);
}

/** Parse and admit the only OpenUI subset the offline renderer can evaluate. */
export function admitPanel(value: unknown): AdmittedPanel {
  if (!isPanelDocument(value)) fail("Panel document is invalid or unsupported");
  const panel = value;
  const tokens = tokenize(panel.source);
  const statements = split(tokens);
  if (
    statements.length !== 1 ||
    statements[0]?.id !== "root" ||
    statements[0]?.idTokenType !== 16
  )
    fail("Panel source must contain only one root assignment");

  const root = parseExpression(statements[0].tokens);
  validateRoot(root, panel);
  const source = `root = ${canonicalExpression(root)}`;
  const originalTokens = withoutNewlinesAndEof(tokens);
  const canonicalTokens = withoutNewlinesAndEof(tokenize(source));
  if (!sameTokens(originalTokens, canonicalTokens))
    fail("Panel source has trailing tokens or unsupported syntax");
  if (lexicalShape(panel.source) !== lexicalShape(source))
    fail("Panel source contains unsupported characters");
  return { panel, source };
}
