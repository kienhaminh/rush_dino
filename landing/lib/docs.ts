import fs from "node:fs";
import path from "node:path";
import { REPO_URL } from "@/components/site/links";
import { type DocFrontmatter, type DocsTocItem, parseFrontmatter, renderDocMarkdown } from "./docs-markdown";

export type DocsNavItem = {
  slug: string;
  title: string;
  description?: string;
  group: string;
  tabId: string;
};

export type DocsNavGroup = {
  group: string;
  items: DocsNavItem[];
};

export type DocsTab = {
  id: string;
  label: string;
  firstSlug: string;
  groups: DocsNavGroup[];
};

export type DocsSearchEntry = {
  slug: string;
  title: string;
  description: string;
  group: string;
  headings: string[];
  excerpt: string;
};

export type DocPage = {
  slug: string;
  title: string;
  description?: string;
  group: string;
  tabId: string;
  html: string;
  toc: DocsTocItem[];
  prev: DocsNavItem | null;
  next: DocsNavItem | null;
  githubEditUrl: string;
};

type NavJsonConfig = {
  tabs: {
    id: string;
    label: string;
    groups: { group: string; pages: string[] }[];
  }[];
};

const DOCS_DIR = path.resolve(process.cwd(), "content", "docs");

function readNavConfig(): NavJsonConfig {
  const cfgPath = path.join(DOCS_DIR, "nav.json");
  return JSON.parse(fs.readFileSync(cfgPath, "utf8")) as NavJsonConfig;
}

function readRawDoc(slug: string): string | null {
  const filePath = path.join(DOCS_DIR, `${slug}.md`);
  if (!fs.existsSync(filePath)) return null;
  return fs.readFileSync(filePath, "utf8");
}

function stripMarkdownForSearch(md: string): string {
  return md
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/<[^>]+>/g, " ")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, " ")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/[#*_`~>|]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/** Returns all top-level documentation tabs with their groups and frontmatter titles. */
export function getDocsTabs(): DocsTab[] {
  const cfg = readNavConfig();

  return cfg.tabs.map((tab) => {
    const groups: DocsNavGroup[] = tab.groups.map((g) => ({
      group: g.group,
      items: g.pages.map((slug) => {
        const raw = readRawDoc(slug);
        const data: DocFrontmatter = raw ? parseFrontmatter(raw).data : {};
        return {
          slug,
          title: data.sidebarTitle ?? data.title ?? slug.split("/").pop() ?? slug,
          description: data.description,
          group: g.group,
          tabId: tab.id,
        };
      }),
    }));

    const firstSlug = groups[0]?.items[0]?.slug ?? "index";
    return {
      id: tab.id,
      label: tab.label,
      firstSlug,
      groups,
    };
  });
}

/** Returns every valid page slug listed in `content/docs/nav.json`. */
export function getAllDocSlugs(): string[] {
  const cfg = readNavConfig();
  return cfg.tabs.flatMap((t) => t.groups.flatMap((g) => g.pages));
}

/** Converts an optional catch-all `slug` route param into a normalized doc slug. */
export function slugFromParams(slug?: string[]): string {
  if (!slug || slug.length === 0) return "index";
  return slug.join("/");
}

/** Builds a lightweight client search index for all docs pages. */
export function getDocsSearchIndex(): DocsSearchEntry[] {
  const tabs = getDocsTabs();
  const entries: DocsSearchEntry[] = [];

  for (const tab of tabs) {
    for (const group of tab.groups) {
      for (const item of group.items) {
        const raw = readRawDoc(item.slug);
        if (!raw) continue;
        const { data, content } = parseFrontmatter(raw);
        const headings: string[] = [];
        for (const m of content.matchAll(/^#{2,3}\s+(.+)$/gm)) {
          headings.push(m[1].trim());
        }
        entries.push({
          slug: item.slug,
          title: data.title ?? item.title,
          description: data.description ?? "",
          group: `${tab.label} · ${group.group}`,
          headings,
          excerpt: stripMarkdownForSearch(content).slice(0, 1200),
        });
      }
    }
  }

  return entries;
}

/** Loads, parses, and renders one documentation page for the given `basePath` (`""` or `"/docs"`). */
export async function getDocPage(slug: string, basePath: string): Promise<DocPage | null> {
  const allSlugs = getAllDocSlugs();
  const validSlugs = new Set(allSlugs);
  if (!validSlugs.has(slug)) return null;

  const raw = readRawDoc(slug);
  if (!raw) return null;

  const { data, content } = parseFrontmatter(raw);
  const { html, toc } = await renderDocMarkdown(content, {
    currentSlug: slug,
    validSlugs,
    basePath,
  });

  const tabs = getDocsTabs();
  const flatItems = tabs.flatMap((t) => t.groups.flatMap((g) => g.items));
  const idx = flatItems.findIndex((item) => item.slug === slug);
  const currentItem = idx >= 0 ? flatItems[idx] : null;

  return {
    slug,
    title: data.title ?? currentItem?.title ?? slug,
    description: data.description,
    group: currentItem?.group ?? "Docs",
    tabId: currentItem?.tabId ?? tabs[0]?.id ?? "start",
    html,
    toc,
    prev: idx > 0 ? flatItems[idx - 1] : null,
    next: idx >= 0 && idx < flatItems.length - 1 ? flatItems[idx + 1] : null,
    githubEditUrl: `${REPO_URL}/blob/main/landing/content/docs/${slug}.md`,
  };
}
