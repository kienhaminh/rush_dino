import type {
  Block,
  BlockType,
  OfficeSection,
  PageStatus,
  PageSummary,
  TableBlock,
} from "./api";

export const STATUS_LABELS: Record<PageStatus, string> = {
  not_started: "Not started",
  in_progress: "In progress",
  in_review: "In review",
  done: "Done",
};

export const SECTION_LABELS: Record<OfficeSection, string> = {
  team: "Team",
  private: "Private",
};

export function newId(): string {
  return (
    globalThis.crypto?.randomUUID?.() ?? Math.random().toString(36).slice(2)
  );
}

export function newTable(): TableBlock {
  const name = newId();
  const kind = newId();
  return {
    name: "Table",
    columns: [
      { id: name, name: "Name" },
      { id: kind, name: "Type" },
    ],
    rows: [],
    view: "table",
    groupBy: kind,
  };
}

export function newBlock(type: BlockType = "paragraph", text = ""): Block {
  const block: Block = { id: newId(), type, text };
  if (type === "table") block.table = newTable();
  return block;
}

/** Turns a block into another kind, keeping its text; a table starts empty. */
export function convertBlock(block: Block, type: BlockType): Block {
  if (type === "table")
    return { id: block.id, type, text: "", table: newTable() };
  return {
    id: block.id,
    type,
    text: block.text,
    checked: type === "todo" ? false : undefined,
  };
}

export interface SlashOption {
  type: BlockType;
  label: string;
  hint: string;
}

export const SLASH_OPTIONS: SlashOption[] = [
  { type: "paragraph", label: "Text", hint: "Start writing plain text" },
  { type: "heading", label: "Heading", hint: "A section heading" },
  { type: "todo", label: "To-do list", hint: "Track tasks with a checklist" },
  { type: "callout", label: "Callout", hint: "Make a note stand out" },
  { type: "table", label: "Table view", hint: "Add a database table" },
];

/** The block menu for a block's text, or null when the text is not a `/` command. */
export function slashMatches(text: string): SlashOption[] | null {
  if (!text.startsWith("/") || text.includes("\n")) return null;
  const query = text.slice(1).trim().toLowerCase();
  return SLASH_OPTIONS.filter(
    (option) =>
      !query ||
      option.label.toLowerCase().includes(query) ||
      option.type.includes(query),
  );
}

export interface PageNode {
  page: PageSummary;
  children: PageNode[];
}

/** The live tree of one section: pages not in Trash whose ancestors are not either. */
export function sectionTree(
  pages: PageSummary[],
  section: OfficeSection,
): PageNode[] {
  const byParent = new Map<string | null, PageSummary[]>();
  for (const page of pages) {
    if (page.trashed) continue;
    const key = page.parentId ?? null;
    byParent.set(key, [...(byParent.get(key) ?? []), page]);
  }
  const build = (parent: string | null): PageNode[] =>
    (byParent.get(parent) ?? []).map((page) => ({
      page,
      children: build(page.id),
    }));
  return build(null).filter((node) => node.page.section === section);
}

/** Pages in Trash themselves (their children went along and are not listed). */
export function trashedPages(pages: PageSummary[]): PageSummary[] {
  return pages.filter((page) => page.trashed);
}

/** Whether the page and every ancestor are out of Trash. */
export function isLive(pages: PageSummary[], id: string): boolean {
  const byId = new Map(pages.map((page) => [page.id, page]));
  let current = byId.get(id);
  while (current) {
    if (current.trashed) return false;
    current = current.parentId ? byId.get(current.parentId) : undefined;
  }
  return byId.has(id);
}

/** Ancestors, top first, for the breadcrumb. */
export function ancestors(pages: PageSummary[], id: string): PageSummary[] {
  const byId = new Map(pages.map((page) => [page.id, page]));
  const out: PageSummary[] = [];
  let parent = byId.get(id)?.parentId;
  while (parent) {
    const page = byId.get(parent);
    if (!page || out.includes(page)) break;
    out.unshift(page);
    parent = page.parentId;
  }
  return out;
}

export function pageTitle(title: string): string {
  return title.trim() || "Untitled";
}

/** Board columns: one per value of the group column, then "No value". */
export function boardGroups(
  table: TableBlock,
): { key: string; label: string; rows: TableBlock["rows"] }[] {
  const group = table.groupBy ?? table.columns[1]?.id ?? table.columns[0]?.id;
  const groups = new Map<string, TableBlock["rows"]>();
  const empty: TableBlock["rows"] = [];
  for (const row of table.rows) {
    const value = (group ? row.cells[group] : "")?.trim() ?? "";
    if (!value) {
      empty.push(row);
      continue;
    }
    groups.set(value, [...(groups.get(value) ?? []), row]);
  }
  const out = [...groups].map(([key, rows]) => ({ key, label: key, rows }));
  if (empty.length || out.length === 0) {
    out.push({ key: "", label: "No value", rows: empty });
  }
  return out;
}

/** "Edited 2m ago" from an ISO time, relative to `now`. */
export function editedAgo(iso: string, now = Date.now()): string {
  const then = Date.parse(iso);
  if (Number.isNaN(then)) return "";
  const minutes = Math.max(0, Math.round((now - then) / 60_000));
  if (minutes < 1) return "Edited just now";
  if (minutes < 60) return `Edited ${minutes}m ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `Edited ${hours}h ago`;
  return `Edited ${new Date(then).toLocaleDateString(undefined, { day: "numeric", month: "short" })}`;
}

const PAGE_HEADER = "[Office page: ";

/** The operator's own words, without the page line the server adds for Main. */
export function stripPageHeader(content: string): string {
  if (!content.startsWith(PAGE_HEADER)) return content;
  const body = content.indexOf("\n\n");
  return body === -1 ? content : content.slice(body + 2);
}

/** The page id in an Office page link (`/spaces/office/<id>`), if it is one. */
export function officeLinkPageId(href: string): string | null {
  const match = /^\/spaces\/office\/([^/?#]+)\/?$/.exec(href);
  if (!match?.[1]) return null;
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return null;
  }
}
