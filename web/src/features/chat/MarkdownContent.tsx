import { memo } from "react";
import Markdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { Table, TableCell } from "@/components/ui/table";
import { cn } from "@/lib/utils";
import { repairMarkdown } from "./markdown";
import { markdownBlocks } from "./markdownBlocks";

const heading =
  (Tag: "h1" | "h2" | "h3" | "h4" | "h5" | "h6"): Components["h1"] =>
  ({ children }) => <Tag className="md-heading">{children}</Tag>;

const components: Components = {
  ...markdownBlocks,
  p: ({ children }) => <p>{children}</p>,
  h1: heading("h1"),
  h2: heading("h2"),
  h3: heading("h3"),
  h4: heading("h4"),
  h5: heading("h5"),
  h6: heading("h6"),
  ul: ({ children }) => <ul className="md-list">{children}</ul>,
  ol: ({ children, start }) => (
    <ol className="md-list" start={start}>
      {children}
    </ol>
  ),
  strong: ({ children }) => <strong className="md-strong">{children}</strong>,
  table: ({ children }) => <Table>{children}</Table>,
  td: ({ children, style }) => (
    <TableCell
      className="min-w-[6em] align-top whitespace-normal"
      style={style}
    >
      {children}
    </TableCell>
  ),
  a: ({ href = "", children }) => {
    const safeHref = safeMarkdownHref(href);
    if (!safeHref) return <>{children}</>;
    return (
      <a
        href={safeHref.href}
        {...(safeHref.external
          ? { target: "_blank", rel: "noopener noreferrer" }
          : {})}
        className="md-link"
      >
        {children}
      </a>
    );
  },
  // Answers are text; opening one fetches nothing remote.
  img: ({ alt }) => <span className="md-image-alt">{alt || "Image"}</span>,
};

const remarkPlugins = [remarkGfm];

/**
 * Parsing is the costly part of a chat render, so an answer re-renders only
 * when its text changes, not on every keystroke in the composer.
 */
export const MarkdownContent = memo(function MarkdownContent({
  content,
  className = "",
}: {
  content: string;
  className?: string;
}) {
  return (
    <div className={cn("rich-text", className)}>
      <Markdown remarkPlugins={remarkPlugins} components={components} skipHtml>
        {repairMarkdown(content)}
      </Markdown>
    </div>
  );
});

function safeMarkdownHref(
  href: string,
): { href: string; external: boolean } | null {
  const value = href.trim();
  if (/^https?:\/\//i.test(value)) {
    try {
      const url = new URL(value);
      if (url.protocol === "https:" || url.protocol === "http:") {
        return { href: url.href, external: true };
      }
    } catch {
      return null;
    }
    return null;
  }

  if (/^(mailto:|tel:)/i.test(value)) {
    return { href: value, external: false };
  }

  if (
    value.startsWith("/") &&
    !value.startsWith("//") &&
    !value.includes("\\")
  ) {
    return { href: value, external: false };
  }
  if (value.startsWith("#")) return { href: value, external: false };
  return null;
}
