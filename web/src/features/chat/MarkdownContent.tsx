import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { createElement, useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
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
              className: "mt-5 mb-2 text-base font-semibold first:mt-0",
            },
            renderInline(part.content),
          );
        }
        if (part.type === "list") {
          return (
            <ul key={index} className="md-list">
              {part.items.map((item, itemIdx) => (
                <li key={itemIdx}>{renderInline(item)}</li>
              ))}
            </ul>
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

type BlockPart =
  | { type: "heading"; level: number; content: string }
  | { type: "paragraph"; content: string }
  | { type: "codeblock"; language?: string; content: string }
  | { type: "list"; items: string[] };

type CopyState = "idle" | "pending" | "copied" | "failed";

function parseMarkdown(text: string): BlockPart[] {
  const blocks: BlockPart[] = [];
  const lines = text.split(/\r?\n/);
  let inCode = false;
  let codeLang = "";
  let codeLines: string[] = [];
  let currentList: string[] = [];
  let currentParagraph: string[] = [];

  const flushParagraph = () => {
    if (currentParagraph.length > 0) {
      blocks.push({
        type: "paragraph",
        content: currentParagraph.join("\n"),
      });
      currentParagraph = [];
    }
  };

  const flushList = () => {
    if (currentList.length > 0) {
      blocks.push({
        type: "list",
        items: [...currentList],
      });
      currentList = [];
    }
  };

  for (const line of lines) {
    if (line.startsWith("```")) {
      if (inCode) {
        blocks.push({
          type: "codeblock",
          language: codeLang || undefined,
          content: codeLines.join("\n"),
        });
        inCode = false;
        codeLines = [];
        codeLang = "";
      } else {
        flushParagraph();
        flushList();
        inCode = true;
        codeLang = line.slice(3).trim();
      }
      continue;
    }

    if (inCode) {
      codeLines.push(line);
      continue;
    }

    const trimmed = line.trim();
    if (!trimmed) {
      flushParagraph();
      flushList();
      continue;
    }

    const heading = /^ {0,3}(#{1,6})[ \t]+(.+)$/.exec(line);
    if (heading) {
      flushParagraph();
      flushList();
      blocks.push({
        type: "heading",
        level: heading[1]!.length,
        content: heading[2]!.replace(/[ \t]+#+[ \t]*$/, "").trim(),
      });
      continue;
    }

    if (trimmed.startsWith("- ") || trimmed.startsWith("* ")) {
      flushParagraph();
      currentList.push(trimmed.slice(2));
      continue;
    }

    if (currentList.length > 0) {
      flushList();
    }

    currentParagraph.push(line);
  }

  if (inCode) {
    blocks.push({
      type: "codeblock",
      language: codeLang || undefined,
      content: codeLines.join("\n"),
    });
  }
  flushParagraph();
  flushList();

  return blocks;
}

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
          {part.slice(2, -2)}
        </strong>
      );
    }
    const linkMatch = /^\[([^\]]+)\]\(([^)]+)\)$/.exec(part);
    if (linkMatch) {
      const [, label = "", url = ""] = linkMatch;
      const workspacePath = workspacePathFromHref(url);
      if (workspacePath) {
        return (
          <Badge
            key={index}
            variant="outline"
            render={<Link to={workspacePath} />}
          >
            {label}
          </Badge>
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
    return part;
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
