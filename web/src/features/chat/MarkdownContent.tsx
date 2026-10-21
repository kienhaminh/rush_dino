import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { createElement, useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { linkLabel, parseMarkdown, splitUrls } from "./markdown";
import { AlertCircle, Check, Copy, LoaderCircle } from "lucide-react";

export function MarkdownContent({
  content,
  className = "",
}: {
  content: string;
  className?: string;
}) {
  const parts = parseMarkdown(content);
  return (
    <div className={cn("rich-text", className)}>
      {parts.map((part, index) => {
        if (part.type === "codeblock") {
          return (
            <CodeBlock
              key={index}
              language={part.language}
              code={part.content}
            />
          );
        }
        if (part.type === "heading") {
          return createElement(
            `h${part.level}`,
            {
              key: index,
              className: "md-heading",
            },
            renderInline(part.content),
          );
        }
        if (part.type === "table") {
          return (
            <Table key={index} className="md-table">
              <TableHeader>
                <TableRow>
                  {part.header.map((cell, column) => (
                    <TableHead
                      key={column}
                      style={{ textAlign: part.align[column] ?? undefined }}
                    >
                      {renderInline(cell)}
                    </TableHead>
                  ))}
                </TableRow>
              </TableHeader>
              <TableBody>
                {part.rows.map((row, rowIndex) => (
                  <TableRow key={rowIndex}>
                    {row.map((cell, column) => (
                      <TableCell
                        key={column}
                        className="min-w-[6em] align-top whitespace-normal"
                        style={{ textAlign: part.align[column] ?? undefined }}
                      >
                        {renderInline(cell)}
                      </TableCell>
                    ))}
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          );
        }
        if (part.type === "list") {
          return createElement(
            part.ordered ? "ol" : "ul",
            { key: index, className: "md-list" },
            part.items.map((item, itemIdx) => (
              <li key={itemIdx}>{renderInline(item)}</li>
            )),
          );
        }
        return (
          <p key={index} className="md-p">
            {renderInline(part.content)}
          </p>
        );
      })}
    </div>
  );
}

export function CodeBlock({
  language,
  code,
}: {
  language?: string;
  code: string;
}) {
  const [copyState, setCopyState] = useState<CopyState>("idle");
  const timer = useRef<number | null>(null);
  const attempt = useRef(0);

  useEffect(() => {
    return () => {
      attempt.current += 1;
      if (timer.current !== null) window.clearTimeout(timer.current);
    };
  }, []);

  const handleCopy = async () => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    const copyAttempt = ++attempt.current;
    setCopyState("pending");
    try {
      if (!navigator.clipboard?.writeText)
        throw new Error("Clipboard unavailable");
      await navigator.clipboard.writeText(code);
      if (attempt.current !== copyAttempt) return;
      setCopyState("copied");
      timer.current = window.setTimeout(() => {
        if (attempt.current === copyAttempt) setCopyState("idle");
      }, 1500);
    } catch {
      if (attempt.current !== copyAttempt) return;
      setCopyState("failed");
      timer.current = window.setTimeout(() => {
        if (attempt.current === copyAttempt) setCopyState("idle");
      }, 4000);
    }
  };
  const label =
    copyState === "pending"
      ? "Copying code…"
      : copyState === "copied"
        ? "Copied to clipboard"
        : copyState === "failed"
          ? "Could not copy code. Please try again."
          : "Copy code";

  return (
    <div className="md-code-block">
      {language ? <div className="md-code-lang">{language}</div> : null}
      <Button
        variant="ghost"
        size="sm"
        type="button"
        className="md-code-copy"
        data-copy-state={copyState}
        disabled={copyState === "pending"}
        onClick={() => void handleCopy()}
        aria-label={label}
        title={label}
      >
        {copyState === "pending" ? (
          <LoaderCircle size={13} className="spin" />
        ) : copyState === "copied" ? (
          <Check size={13} />
        ) : copyState === "failed" ? (
          <AlertCircle size={13} className="text-destructive" />
        ) : (
          <Copy size={13} />
        )}
      </Button>
      {copyState !== "idle" ? (
        <span
          className="md-copy-feedback"
          role="status"
          aria-live="polite"
          data-copy-state={copyState}
        >
          {copyState === "pending"
            ? "Copying…"
            : copyState === "copied"
              ? "Copied"
              : "Could not copy; try again."}
        </span>
      ) : null}
      <pre>
        <code>{code}</code>
      </pre>
    </div>
  );
}

type CopyState = "idle" | "pending" | "copied" | "failed";

function renderInline(text: string): React.ReactNode[] {
  // Regex for inline code `...`, bold **...**, and links [text](url)
  const regex = /(`[^`]+`|\*\*[^*]+\*\*|\[[^\]]+\]\([^)]+\))/g;
  const parts = text.split(regex);

  return parts.map((part, index) => {
    if (part.startsWith("`") && part.endsWith("`") && part.length >= 2) {
      return (
        <code key={index} className="md-inline-code">
          {part.slice(1, -1)}
        </code>
      );
    }
    if (part.startsWith("**") && part.endsWith("**") && part.length >= 4) {
      return (
        <strong key={index} className="md-strong">
          {renderInline(part.slice(2, -2))}
        </strong>
      );
    }
    const linkMatch = /^\[([^\]]+)\]\(([^)]+)\)$/.exec(part);
    if (linkMatch) {
      const [, rawLabel = "", url = ""] = linkMatch;
      const label = linkLabel(rawLabel);
      const workspacePath = workspacePathFromHref(url);
      if (workspacePath) {
        return (
          <Link key={index} to={workspacePath} className="md-link">
            {label}
          </Link>
        );
      }
      const safeHref = safeMarkdownHref(url);
      if (!safeHref) return label;
      return (
        <a
          key={index}
          href={safeHref.href}
          {...(safeHref.external
            ? { target: "_blank", rel: "noopener noreferrer" }
            : {})}
          className="md-link"
        >
          {label}
        </a>
      );
    }
    return splitUrls(part).map((piece, pieceIdx) => {
      if (typeof piece === "string") return piece;
      const href = safeMarkdownHref(piece.url);
      if (!href) return piece.url;
      return (
        <a
          key={`${index}-${pieceIdx}`}
          href={href.href}
          target="_blank"
          rel="noopener noreferrer"
          className="md-link"
        >
          {piece.url}
        </a>
      );
    });
  });
}

function workspacePathFromHref(href: string): string | null {
  try {
    const url = new URL(href.trim());
    if (
      url.protocol !== "rushdino:" ||
      !["projects", "workflows"].includes(url.hostname) ||
      url.search ||
      url.hash
    ) {
      return null;
    }
    const encodedId = url.pathname.slice(1).replace(/\/$/, "");
    if (!encodedId || encodedId.includes("/")) return null;
    const id = decodeURIComponent(encodedId);
    return id ? `/${url.hostname}/${encodeURIComponent(id)}` : null;
  } catch {
    return null;
  }
}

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
