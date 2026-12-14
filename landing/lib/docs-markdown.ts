import path from "node:path";
import type { Element, ElementContent, Root, Text } from "hast";
import { render as renderMermaid } from "pele";
import rehypeRaw from "rehype-raw";
import rehypeSlug from "rehype-slug";
import rehypeStringify from "rehype-stringify";
import remarkGfm from "remark-gfm";
import remarkParse from "remark-parse";
import remarkRehype from "remark-rehype";
import { createHighlighter, type Highlighter } from "shiki";
import { unified } from "unified";
import { visit } from "unist-util-visit";
import { REPO_URL } from "@/components/site/links";
import { renderCardIconSvg } from "./docs-icons";

export type DocFrontmatter = {
  title?: string;
  sidebarTitle?: string;
  description?: string;
};

export type DocsTocItem = {
  id: string;
  text: string;
  level: 2 | 3;
};

const PRELOADED_LANGS = [
  "bash",
  "sh",
  "shell",
  "zsh",
  "json",
  "toml",
  "yaml",
  "rust",
  "typescript",
  "tsx",
  "javascript",
  "jsx",
  "sql",
  "markdown",
  "diff",
  "dockerfile",
  "http",
  "ini",
  "text",
];

let highlighterPromise: Promise<Highlighter> | null = null;

function getHighlighter(): Promise<Highlighter> {
  if (!highlighterPromise) {
    highlighterPromise = createHighlighter({
      themes: ["github-light", "github-dark"],
      langs: PRELOADED_LANGS,
    });
  }
  return highlighterPromise;
}

/** Parses leading YAML frontmatter (`title`, `sidebarTitle`, `description`) from a Markdown file. */
export function parseFrontmatter(raw: string): { data: DocFrontmatter; content: string } {
  const normalized = raw.replace(/\r\n/g, "\n");
  const match = normalized.match(/^---\n([\s\S]*?)\n---\n?([\s\S]*)$/);
  if (!match) {
    return { data: {}, content: normalized };
  }

  const data: DocFrontmatter = {};
  for (const line of match[1].split("\n")) {
    const kv = line.match(/^([A-Za-z0-9_]+)\s*:\s*(.*)$/);
    if (!kv) continue;
    const key = kv[1];
    let val = kv[2].trim();
    if (
      (val.startsWith('"') && val.endsWith('"')) ||
      (val.startsWith("'") && val.endsWith("'"))
    ) {
      val = val.slice(1, -1);
    }
    if (key === "title") data.title = val;
    else if (key === "sidebarTitle") data.sidebarTitle = val;
    else if (key === "description") data.description = val;
  }

  return { data, content: match[2] };
}

/**
 * Resolves a Markdown link target relative to `currentSlug` inside `docs/`.
 * Links to other docs pages map to `${basePath}/${slug}` (or `/` for `index`);
 * links pointing outside `docs/` map to `${REPO_URL}/blob/main/...`.
 */
export function resolveDocHref(
  rawHref: string,
  currentSlug: string,
  validSlugs: Set<string>,
  basePath: string,
): { href: string; external: boolean } {
  const href = rawHref.trim();
  if (!href || href.startsWith("#")) {
    return { href, external: false };
  }
  if (href.startsWith("http://") || href.startsWith("https://")) {
    return { href, external: true };
  }
  if (href.startsWith("mailto:")) {
    return { href, external: false };
  }

  const hashIdx = href.indexOf("#");
  const pathPart = hashIdx === -1 ? href : href.slice(0, hashIdx);
  const hashPart = hashIdx === -1 ? "" : href.slice(hashIdx);

  if (!pathPart) {
    return { href: hashPart, external: false };
  }

  const normalizedCandidate = pathPart.startsWith("/")
    ? pathPart.slice(1).replace(/\.md$/i, "")
    : path.posix
        .normalize(path.posix.join(path.posix.dirname(currentSlug), pathPart))
        .replace(/\.md$/i, "");

  if (validSlugs.has(normalizedCandidate)) {
    const targetPath =
      normalizedCandidate === "index"
        ? basePath || "/"
        : `${basePath}/${normalizedCandidate}`;
    return { href: `${targetPath}${hashPart}`, external: false };
  }

  // External repo-relative links (e.g. ../../deploy/railway/README.md)
  const cleanRel = pathPart.replace(/^(\.\.\/)+/, "").replace(/^\.\//, "");
  return {
    href: `${REPO_URL}/blob/main/${cleanRel}${hashPart}`,
    external: true,
  };
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function renderInlineMarkdownSync(md: string): string {
  const processor = unified()
    .use(remarkParse)
    .use(remarkGfm)
    .use(remarkRehype, { allowDangerousHtml: true })
    .use(rehypeRaw)
    .use(rehypeStringify);
  return String(processor.processSync(md.trim()));
}

function parseTagAttrs(attrStr: string): Record<string, string> {
  const attrs: Record<string, string> = {};
  const re = /([A-Za-z0-9_-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|\{([^}]*)\})/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(attrStr)) !== null) {
    attrs[m[1]] = m[2] ?? m[3] ?? m[4] ?? "";
  }
  return attrs;
}

const CALLOUT_LABELS: Record<string, string> = {
  info: "Info",
  note: "Note",
  warning: "Warning",
  tip: "Tip",
};

function transformMintlifySegment(segment: string): string {
  let out = segment;

  // <CardGroup cols={2}> ... </CardGroup>
  out = out.replace(
    /<CardGroup([^>]*)>([\s\S]*?)<\/CardGroup>/g,
    (_full, attrStr: string, inner: string) => {
      const groupAttrs = parseTagAttrs(attrStr);
      const cols = groupAttrs.cols ?? "2";
      const cardsHtml: string[] = [];
      const cardRe = /<Card([^>]*)>([\s\S]*?)<\/Card>/g;
      let cm: RegExpExecArray | null;
      while ((cm = cardRe.exec(inner)) !== null) {
        const cardAttrs = parseTagAttrs(cm[1]);
        const title = cardAttrs.title ?? "";
        const href = cardAttrs.href ?? "#";
        const iconSvg = renderCardIconSvg(cardAttrs.icon);
        const bodyHtml = renderInlineMarkdownSync(cm[2]);
        cardsHtml.push(
          `<a class="docs-card spotlight" href="${escapeHtml(href)}">` +
            `<div class="docs-card-icon">${iconSvg}</div>` +
            `<div class="docs-card-body">` +
            `<div class="docs-card-title">${escapeHtml(title)}</div>` +
            `<div class="docs-card-desc">${bodyHtml}</div>` +
            `</div>` +
            `</a>`,
        );
      }
      return `\n<div class="docs-card-group" data-cols="${escapeHtml(cols)}">\n${cardsHtml.join("\n")}\n</div>\n`;
    },
  );

  // <Info>, <Note>, <Warning>, <Tip>
  out = out.replace(
    /<(Info|Note|Warning|Tip)\b[^>]*>([\s\S]*?)<\/\1>/g,
    (_full, tagName: string, inner: string) => {
      const tone = tagName.toLowerCase();
      const label = CALLOUT_LABELS[tone] ?? tagName;
      const bodyHtml = renderInlineMarkdownSync(inner);
      return (
        `\n<div class="docs-callout" data-tone="${tone}">` +
        `<div class="docs-callout-label">${label}</div>` +
        `<div class="docs-callout-body">${bodyHtml}</div>` +
        `</div>\n`
      );
    },
  );

  return out;
}

/**
 * Splits markdown on fenced code blocks (``` or ~~~) so Mintlify tags
 * inside code examples are never rewritten.
 */
function preprocessMintlify(markdown: string): string {
  const lines = markdown.split("\n");
  const segments: { fenced: boolean; lines: string[] }[] = [];
  let inFence = false;
  let fenceChar = "";
  let fenceLen = 0;
  let current: string[] = [];

  for (const line of lines) {
    const trimmed = line.trimStart();
    const match = trimmed.match(/^(`{3,}|~{3,})/);
    if (!inFence && match) {
      if (current.length > 0) {
        segments.push({ fenced: false, lines: current });
        current = [];
      }
      inFence = true;
      fenceChar = match[1][0];
      fenceLen = match[1].length;
      current.push(line);
    } else if (
      inFence &&
      match &&
      match[1][0] === fenceChar &&
      match[1].length >= fenceLen &&
      trimmed.slice(match[1].length).trim() === ""
    ) {
      current.push(line);
      segments.push({ fenced: true, lines: current });
      current = [];
      inFence = false;
    } else {
      current.push(line);
    }
  }
  if (current.length > 0) {
    segments.push({ fenced: inFence, lines: current });
  }

  return segments
    .map((seg) => (seg.fenced ? seg.lines.join("\n") : transformMintlifySegment(seg.lines.join("\n"))))
    .join("\n");
}

function getTextContent(node: ElementContent): string {
  if (node.type === "text") return node.value;
  if (node.type === "element") return node.children.map(getTextContent).join("");
  return "";
}

function extractTextFromElement(el: Element): string {
  return el.children.map(getTextContent).join("").trim();
}

/** Renders a documentation Markdown body into HTML, collecting H2/H3 TOC entries. */
export async function renderDocMarkdown(
  markdownBody: string,
  options: { currentSlug: string; validSlugs: Set<string>; basePath: string },
): Promise<{ html: string; toc: DocsTocItem[] }> {
  const preprocessed = preprocessMintlify(markdownBody);
  const toc: DocsTocItem[] = [];
  const highlighter = await getHighlighter();
  const loadedLangs = new Set(highlighter.getLoadedLanguages());

  const processor = unified()
    .use(remarkParse)
    .use(remarkGfm)
    .use(remarkRehype, { allowDangerousHtml: true })
    .use(rehypeRaw)
    .use(rehypeSlug);

  const hast = (await processor.run(processor.parse(preprocessed))) as Root;

  // Collect code blocks to highlight asynchronously, and mutate links/tables/headings in-place.
  const codeReplacements: { parent: Element | Root; index: number; lang: string; code: string }[] = [];

  visit(hast, "element", (node: Element, index, parent) => {
    if (!parent || index === undefined) return;

    // 1. Collect H2/H3 for TOC and append anchor link
    if (node.tagName === "h2" || node.tagName === "h3") {
      const id = typeof node.properties?.id === "string" ? node.properties.id : "";
      const text = extractTextFromElement(node);
      if (id && text) {
        toc.push({
          id,
          text,
          level: node.tagName === "h2" ? 2 : 3,
        });
        node.children.push({
          type: "element",
          tagName: "a",
          properties: {
            className: ["docs-heading-anchor"],
            href: `#${id}`,
            ariaLabel: `Link to ${text}`,
          },
          children: [{ type: "text", value: "#" }],
        });
      }
      return;
    }

    // 2. Rewrite links
    if (node.tagName === "a" && typeof node.properties?.href === "string") {
      const resolved = resolveDocHref(
        node.properties.href,
        options.currentSlug,
        options.validSlugs,
        options.basePath,
      );
      node.properties.href = resolved.href;
      if (resolved.external) {
        node.properties.target = "_blank";
        node.properties.rel = ["noopener", "noreferrer"];
      }
      return;
    }

    // 3. Wrap tables for horizontal scroll
    if (node.tagName === "table") {
      const wrapper: Element = {
        type: "element",
        tagName: "div",
        properties: { className: ["docs-table-wrap"] },
        children: [node],
      };
      (parent as Element | Root).children[index] = wrapper;
      return;
    }

    // 4. Identify <pre><code> blocks
    if (node.tagName === "pre" && node.children.length === 1) {
      const child = node.children[0];
      if (child.type === "element" && child.tagName === "code") {
        const classList = Array.isArray(child.properties?.className)
          ? child.properties.className.map(String)
          : [];
        const langClass = classList.find((c) => c.startsWith("language-"));
        const lang = langClass ? langClass.slice("language-".length).toLowerCase() : "text";
        const code = extractTextFromElement(child);
        codeReplacements.push({ parent: parent as Element | Root, index, lang, code });
      }
    }
  });

  // Replace <pre><code> blocks with pre-rendered Mermaid SVGs or Shiki-highlighted blocks
  for (const item of codeReplacements) {
    if (item.lang === "mermaid") {
      try {
        const { svg } = renderMermaid(item.code);
        item.parent.children[item.index] = {
          type: "raw",
          value: `<div class="docs-mermaid">${svg}</div>`,
        } as unknown as ElementContent;
      } catch {
        const fallbackNode: Element = {
          type: "element",
          tagName: "div",
          properties: { className: ["docs-mermaid"] },
          children: [
            {
              type: "element",
              tagName: "pre",
              properties: { className: ["docs-mermaid-fallback"] },
              children: [
                {
                  type: "element",
                  tagName: "code",
                  properties: {},
                  children: [{ type: "text", value: item.code } as Text],
                },
              ],
            },
          ],
        };
        item.parent.children[item.index] = fallbackNode;
      }
      continue;
    }

    let shikiLang = item.lang || "text";
    if (!loadedLangs.has(shikiLang)) {
      try {
        await highlighter.loadLanguage(shikiLang as never);
        loadedLangs.add(shikiLang);
      } catch {
        shikiLang = "text";
      }
    }

    const shikiHast = highlighter.codeToHast(item.code, {
      lang: shikiLang,
      themes: { light: "github-light", dark: "github-dark" },
      defaultColor: false,
    });
    const shikiChildren = shikiHast.children as ElementContent[];

    const wrapper: Element = {
      type: "element",
      tagName: "div",
      properties: {
        className: ["docs-code-block"],
        dataLang: item.lang || "text",
      },
      children: [
        {
          type: "element",
          tagName: "div",
          properties: { className: ["docs-code-header"] },
          children: [
            {
              type: "element",
              tagName: "span",
              properties: { className: ["docs-code-lang"] },
              children: [{ type: "text", value: item.lang || "text" }],
            },
            {
              type: "element",
              tagName: "button",
              properties: {
                type: "button",
                className: ["docs-copy-btn"],
                dataCopyCode: "true",
              },
              children: [{ type: "text", value: "Copy" }],
            },
          ],
        },
        ...shikiChildren,
      ],
    };

    item.parent.children[item.index] = wrapper;
  }

  const html = unified().use(rehypeStringify, { allowDangerousHtml: true }).stringify(hast);
  return { html, toc };
}
