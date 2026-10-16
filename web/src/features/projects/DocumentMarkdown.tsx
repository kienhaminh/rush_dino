import Markdown, { defaultUrlTransform, type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import "./DocumentMarkdown.css";
import {
  Table,
  TableHeader,
  TableBody,
  TableRow,
  TableHead,
  TableCell,
} from "@/components/ui/table";
import { CodeBlock } from "../chat/MarkdownContent";

const components: Components = {
  table: ({ children }) => (
    <div
      className="document-markdown-table"
      tabIndex={0}
      role="region"
      aria-label="Document table"
    >
      <Table>{children}</Table>
    </div>
  ),
  thead: ({ children }) => <TableHeader>{children}</TableHeader>,
  tbody: ({ children }) => <TableBody>{children}</TableBody>,
  tr: ({ children }) => <TableRow>{children}</TableRow>,
  th: ({ children, style }) => <TableHead style={style}>{children}</TableHead>,
  td: ({ children, style }) => <TableCell style={style}>{children}</TableCell>,
  pre: ({ node }) => {
    const code = node?.children.find(
      (child) => child.type === "element" && child.tagName === "code",
    );
    if (!code || code.type !== "element") return null;
    const text = code.children
      .map((child) => (child.type === "text" ? child.value : ""))
      .join("");
    const classes = code.properties.className;
    const language = Array.isArray(classes)
      ? classes
          .map(String)
          .find((value) => value.startsWith("language-"))
          ?.slice(9)
      : undefined;
    return <CodeBlock language={language} code={text.replace(/\n$/, "")} />;
  },
  code: ({ children }) => <code className="md-inline-code">{children}</code>,
  a: ({ href, children }) => (
    <a
      href={href}
      {...(/^https?:\/\//i.test(href ?? "")
        ? { target: "_blank", rel: "noopener noreferrer" }
        : {})}
    >
      {children}
    </a>
  ),
  // Documents are local text; do not fetch remote resources just by opening one.
  img: ({ alt }) => (
    <span className="document-image-alt">{alt || "Image"}</span>
  ),
};

export function DocumentMarkdown({ content }: { content: string }) {
  const frontmatter =
    /^\uFEFF?---[ \t]*\r?\n([\s\S]*?)\r?\n(?:---|\.\.\.)[ \t]*(?:\r?\n|$)/.exec(
      content,
    );
  const body = frontmatter ? content.slice(frontmatter[0].length) : content;
  return (
    <div className="document-markdown">
      {frontmatter ? (
        <details className="document-frontmatter">
          <summary>Metadata</summary>
          <CodeBlock language="yaml" code={frontmatter[1]!} />
        </details>
      ) : null}
      <Markdown
        remarkPlugins={[remarkGfm]}
        components={components}
        urlTransform={defaultUrlTransform}
        skipHtml
      >
        {body}
      </Markdown>
    </div>
  );
}
