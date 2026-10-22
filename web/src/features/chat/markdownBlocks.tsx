// Markdown pieces shared by chat answers and Project documents.

import type { Components } from "react-markdown";
import { CodeBlock } from "./CodeBlock";
import {
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

/** Fenced code, table rows and inline code, the same in every Markdown view. */
export const markdownBlocks: Components = {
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
};
