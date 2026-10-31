import Markdown, { defaultUrlTransform, type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import "./DocumentMarkdown.css";
import { Table } from "@/components/ui/table";
import { CodeBlock } from "../chat/CodeBlock";
import { markdownBlocks } from "../chat/markdownBlocks";
import type { ProjectDocument } from "./library-api";

type ProjectLinkContext = {
  document: ProjectDocument;
  documents: ProjectDocument[];
  onSelectDocument: (document: ProjectDocument) => void;
  onUnsupportedLocalLink: (message: string) => void;
};

function resolveProjectDocumentPath(currentPath: string, href: string) {
  const pathEnd = href.search(/[?#]/);
  const linkPath = pathEnd < 0 ? href : href.slice(0, pathEnd);
  if (!linkPath || linkPath.startsWith("/") || linkPath.startsWith("\\")) {
    return null;
  }

  const path = currentPath.split("/").slice(0, -1);
  for (const encodedSegment of linkPath.split("/")) {
    let segment: string;
    try {
      segment = decodeURIComponent(encodedSegment);
    } catch {
      return null;
    }
    if (segment.includes("/") || segment.includes("\\")) return null;
    if (!segment || segment === ".") continue;
    if (segment === "..") {
      if (!path.length) return null;
      path.pop();
    } else {
      path.push(segment);
    }
  }

  const resolved = path.join("/");
  return /\.(md|markdown)$/i.test(resolved) ? resolved : null;
}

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
  ...markdownBlocks,
  // Documents are local text; do not fetch remote resources just by opening one.
  img: ({ alt }) => (
    <span className="document-image-alt">{alt || "Image"}</span>
  ),
};

export function DocumentMarkdown({
  content,
  projectLinkContext,
}: {
  content: string;
  projectLinkContext?: ProjectLinkContext;
}) {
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
        components={{
          ...components,
          a: ({ href, children }) => {
            const external = /^(?:[a-z][a-z\d+.-]*:|\/\/)/i.test(href ?? "");
            if (
              !projectLinkContext ||
              !href ||
              href.startsWith("#") ||
              external
            ) {
              return (
                <a
                  href={href}
                  {...(/^https?:\/\//i.test(href ?? "")
                    ? { target: "_blank", rel: "noopener noreferrer" }
                    : {})}
                >
                  {children}
                </a>
              );
            }

            const resolvedPath = resolveProjectDocumentPath(
              projectLinkContext.document.path,
              href,
            );
            const target = resolvedPath
              ? projectLinkContext.documents.find(
                  (document) =>
                    document.root === projectLinkContext.document.root &&
                    document.path === resolvedPath,
                )
              : null;
            const unsupportedMessage = !resolvedPath
              ? "This local link cannot be opened because it leaves the registered Project folder or does not point to a Markdown document."
              : `“${resolvedPath}” is not available in the registered Project Markdown documents.`;

            return (
              <a
                href={target ? href : undefined}
                role={target ? undefined : "link"}
                tabIndex={target ? undefined : 0}
                aria-disabled={target ? undefined : true}
                title={
                  target
                    ? undefined
                    : "This local link is outside the registered Project Markdown documents"
                }
                onClick={(event) => {
                  event.preventDefault();
                  if (target) {
                    projectLinkContext.onSelectDocument(target);
                  } else {
                    projectLinkContext.onUnsupportedLocalLink(
                      unsupportedMessage,
                    );
                  }
                }}
                onKeyDown={(event) => {
                  if (!target && event.key === "Enter") {
                    event.preventDefault();
                    projectLinkContext.onUnsupportedLocalLink(
                      unsupportedMessage,
                    );
                  }
                }}
              >
                {children}
              </a>
            );
          },
        }}
        urlTransform={defaultUrlTransform}
        skipHtml
      >
        {body}
      </Markdown>
    </div>
  );
}
