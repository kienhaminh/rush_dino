import { useMemo, useState } from "react";
import {
  ChevronDown,
  ChevronRight,
  FileText,
  House,
  Plus,
  Search,
  Trash2,
} from "lucide-react";
import { cn } from "cn";
import type { OfficeSection, PageSummary } from "./api";
import {
  SECTION_LABELS,
  pageTitle,
  sectionTree,
  type PageNode,
} from "./officeModel";

/** Indent per tree level: 8 px, then 16 px a level. */
const DEPTH_PADDING = ["pl-2", "pl-6", "pl-10", "pl-14"];

export type OfficeView = "home" | "trash" | "page";

const rowClass =
  "group/row flex h-7 w-full min-w-0 items-center gap-2 rounded-md px-2 text-left text-sm text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:outline-2 focus-visible:outline-signal aria-[current=true]:bg-sidebar-accent aria-[current=true]:font-medium aria-[current=true]:text-foreground";

/** A page's initial on a tinted tile, standing in for a page icon. */
function PageInitial({ title }: { title: string }) {
  return (
    <span
      aria-hidden="true"
      className="grid size-[18px] shrink-0 place-items-center rounded-sm bg-accent text-xs font-semibold text-accent-foreground"
    >
      {pageTitle(title).charAt(0).toUpperCase()}
    </span>
  );
}

export function PageTree({
  pages,
  view,
  activeId,
  onOpenHome,
  onOpenTrash,
  onSelect,
  onCreate,
  creating,
}: {
  pages: PageSummary[];
  view: OfficeView;
  activeId?: string;
  onOpenHome: () => void;
  onOpenTrash: () => void;
  onSelect: (id: string) => void;
  onCreate: (input: { section: OfficeSection; parentId?: string }) => void;
  creating: boolean;
}) {
  const [query, setQuery] = useState("");
  const [folded, setFolded] = useState<ReadonlySet<string>>(new Set());
  const matches = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return null;
    return pages.filter(
      (page) =>
        !page.trashed && pageTitle(page.title).toLowerCase().includes(q),
    );
  }, [pages, query]);
  const trashCount = pages.filter((page) => page.trashed).length;

  const toggle = (id: string) =>
    setFolded((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const renderNode = (node: PageNode, depth: number) => {
    const open = !folded.has(node.page.id);
    const current = view === "page" && node.page.id === activeId;
    return (
      <li key={node.page.id}>
        <div
          className={cn(rowClass, "pr-1", DEPTH_PADDING[Math.min(depth, 3)])}
          aria-current={current ? "true" : undefined}
        >
          <button
            type="button"
            className="grid size-4 shrink-0 place-items-center rounded-sm text-subtle-foreground hover:bg-sidebar-accent"
            aria-label={`${open ? "Fold" : "Unfold"} ${pageTitle(node.page.title)}`}
            aria-expanded={node.children.length ? open : undefined}
            onClick={() => toggle(node.page.id)}
            disabled={!node.children.length}
          >
            {node.children.length ? (
              open ? (
                <ChevronDown className="size-2.5" />
              ) : (
                <ChevronRight className="size-2.5" />
              )
            ) : (
              <FileText className="size-3.5 text-icon" />
            )}
          </button>
          {depth === 0 ? <PageInitial title={node.page.title} /> : null}
          <button
            type="button"
            className="min-w-0 flex-1 truncate text-left outline-none"
            onClick={() => onSelect(node.page.id)}
          >
            {pageTitle(node.page.title)}
          </button>
          <button
            type="button"
            className="grid size-5 shrink-0 place-items-center rounded-sm text-icon opacity-0 group-hover/row:opacity-100 hover:bg-sidebar-accent focus-visible:opacity-100"
            aria-label={`New page in ${pageTitle(node.page.title)}`}
            disabled={creating}
            onClick={() => {
              setFolded((current) => {
                const next = new Set(current);
                next.delete(node.page.id);
                return next;
              });
              onCreate({ section: node.page.section, parentId: node.page.id });
            }}
          >
            <Plus className="size-3.5" />
          </button>
        </div>
        {open && node.children.length ? (
          <ul>{node.children.map((child) => renderNode(child, depth + 1))}</ul>
        ) : null}
      </li>
    );
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-px overflow-y-auto px-1.5 py-2">
      <div className="flex h-8 items-center gap-2 px-2 font-semibold text-foreground">
        <span
          aria-hidden="true"
          className="grid size-5 place-items-center rounded-control-sm bg-foreground text-xs font-bold text-background"
        >
          R
        </span>
        RushDino Office
      </div>
      <label className={cn(rowClass, "cursor-text")}>
        <Search className="size-4 shrink-0 text-icon" aria-hidden="true" />
        <input
          type="search"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder="Search"
          aria-label="Search pages"
          className="min-w-0 flex-1 bg-transparent outline-none placeholder:text-muted-foreground"
        />
      </label>
      <button
        type="button"
        className={rowClass}
        aria-current={view === "home" ? "true" : undefined}
        onClick={onOpenHome}
      >
        <House className="size-4 shrink-0 text-icon" aria-hidden="true" />
        Home
      </button>

      {matches ? (
        <>
          <div className="mt-3 flex h-7 items-center px-2 text-xs font-medium text-subtle-foreground">
            Results
          </div>
          {matches.length ? (
            <ul>
              {matches.map((page) => (
                <li key={page.id}>
                  <button
                    type="button"
                    className={rowClass}
                    aria-current={
                      view === "page" && page.id === activeId
                        ? "true"
                        : undefined
                    }
                    onClick={() => onSelect(page.id)}
                  >
                    <FileText
                      className="size-4 shrink-0 text-icon"
                      aria-hidden="true"
                    />
                    <span className="truncate">{pageTitle(page.title)}</span>
                  </button>
                </li>
              ))}
            </ul>
          ) : (
            <p className="px-2 text-xs text-subtle-foreground">
              No pages match.
            </p>
          )}
        </>
      ) : (
        (["team", "private"] as const).map((section) => {
          const tree = sectionTree(pages, section);
          return (
            <section key={section} aria-label={SECTION_LABELS[section]}>
              <div className="mt-3 flex h-7 items-center px-2 text-xs font-medium text-subtle-foreground">
                {SECTION_LABELS[section]}
                <button
                  type="button"
                  className="ml-auto grid size-5 place-items-center rounded-sm text-icon hover:bg-muted"
                  aria-label={`New page in ${SECTION_LABELS[section]}`}
                  disabled={creating}
                  onClick={() => onCreate({ section })}
                >
                  <Plus className="size-3.5" />
                </button>
              </div>
              {tree.length ? (
                <ul>{tree.map((node) => renderNode(node, 0))}</ul>
              ) : (
                <p className="px-2 text-xs text-subtle-foreground">
                  No pages yet.
                </p>
              )}
            </section>
          );
        })
      )}

      <div className="flex-1" />
      <button
        type="button"
        className={rowClass}
        aria-current={view === "trash" ? "true" : undefined}
        onClick={onOpenTrash}
      >
        <Trash2 className="size-4 shrink-0 text-icon" aria-hidden="true" />
        Trash
        {trashCount ? (
          <span className="ml-auto text-xs text-subtle-foreground">
            {trashCount}
          </span>
        ) : null}
      </button>
    </div>
  );
}
