/** A folder or file in the side panel's tree. */
export interface TreeNode {
  name: string;
  /** The path from the project folder, `/`-separated. */
  path: string;
  /** Folders first, then files, each by name; `undefined` for a file. */
  children?: TreeNode[];
}

/** The nested tree for a flat, `/`-separated file list. */
export function buildTree(files: string[]): TreeNode[] {
  const root: TreeNode = { name: "", path: "", children: [] };
  for (const file of files) {
    const parts = file.split("/").filter(Boolean);
    let node = root;
    parts.forEach((part, index) => {
      const path = parts.slice(0, index + 1).join("/");
      const isFile = index === parts.length - 1;
      let child = node.children!.find(
        (c) => c.name === part && !c.children === isFile,
      );
      if (!child) {
        child = isFile
          ? { name: part, path }
          : { name: part, path, children: [] };
        node.children!.push(child);
      }
      node = child;
    });
  }
  sortTree(root);
  return root.children!;
}

function sortTree(node: TreeNode) {
  if (!node.children) return;
  node.children.sort((a, b) => {
    if (Boolean(a.children) !== Boolean(b.children)) return a.children ? -1 : 1;
    return a.name.localeCompare(b.name);
  });
  node.children.forEach(sortTree);
}

export function isMarkdown(path: string): boolean {
  return /\.(md|mdx|markdown)$/i.test(path);
}

/** A raster image the panel shows from the raw route; SVG stays source, since it can carry script. */
export function isImage(path: string): boolean {
  return /\.(png|jpe?g|gif|webp|avif|bmp|ico)$/i.test(path);
}

/**
 * The project path a Markdown file's relative link `src` points to, or `null` when it is remote,
 * absolute, or climbs out of the project.
 */
export function resolveProjectPath(
  fromFile: string,
  src: string,
): string | null {
  const value = src.trim().split(/[?#]/)[0];
  if (!value || value.startsWith("/") || value.startsWith("\\")) return null;
  // A scheme (`https:`, `data:`, `file:`) or a protocol-relative URL is not a project file.
  if (/^[a-z][a-z0-9+.-]*:/i.test(value)) return null;
  let decoded: string;
  try {
    decoded = decodeURIComponent(value);
  } catch {
    return null;
  }
  const parts = fromFile.split("/").slice(0, -1);
  for (const part of decoded.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (parts.length === 0) return null;
      parts.pop();
    } else parts.push(part);
  }
  const path = parts.join("/");
  return path && !parts.some((part) => part.toLowerCase() === ".git")
    ? path
    : null;
}

/** The project's Markdown files, top-level guides (`README`, `AGENTS.md`, …) first. */
export function docFiles(files: string[]): string[] {
  const rank = (path: string) => {
    const name = path.toLowerCase();
    if (name === "readme.md") return 0;
    if (!name.includes("/")) return 1;
    if (name.startsWith("docs/")) return 2;
    return 3;
  };
  return files
    .filter(isMarkdown)
    .sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
}

export type DiffLine =
  | { kind: "hunk"; text: string }
  | {
      kind: "add" | "del" | "context";
      text: string;
      oldLine: number | null;
      newLine: number | null;
    };

/** The lines of a unified diff from its first hunk on, numbered on both sides. */
export function parsePatch(patch: string): DiffLine[] {
  const lines: DiffLine[] = [];
  let oldLine = 0;
  let newLine = 0;
  let inHunk = false;
  for (const raw of patch.split("\n")) {
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(raw);
    if (hunk) {
      oldLine = Number(hunk[1]);
      newLine = Number(hunk[2]);
      inHunk = true;
      lines.push({ kind: "hunk", text: raw });
      continue;
    }
    if (!inHunk || raw.startsWith("\\")) continue;
    if (raw.startsWith("+")) {
      lines.push({
        kind: "add",
        text: raw.slice(1),
        oldLine: null,
        newLine: newLine++,
      });
    } else if (raw.startsWith("-")) {
      lines.push({
        kind: "del",
        text: raw.slice(1),
        oldLine: oldLine++,
        newLine: null,
      });
    } else if (raw.startsWith(" ")) {
      lines.push({
        kind: "context",
        text: raw.slice(1),
        oldLine: oldLine++,
        newLine: newLine++,
      });
    } else if (raw.startsWith("diff --git")) {
      inHunk = false;
    }
  }
  return lines;
}

/** "12 KB" / "1.2 MB" for a byte count. */
export function sizeText(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

const EXTENSION_LANGUAGES: Record<string, string> = {
  bash: "bash",
  c: "c",
  cc: "cpp",
  cjs: "javascript",
  cpp: "cpp",
  css: "css",
  diff: "diff",
  go: "go",
  h: "c",
  hpp: "cpp",
  html: "xml",
  ini: "ini",
  java: "java",
  js: "javascript",
  json: "json",
  jsx: "javascript",
  kt: "kotlin",
  md: "markdown",
  mdx: "markdown",
  mjs: "javascript",
  patch: "diff",
  py: "python",
  rb: "ruby",
  rs: "rust",
  scss: "scss",
  sh: "bash",
  sql: "sql",
  svg: "xml",
  swift: "swift",
  toml: "ini",
  ts: "typescript",
  tsx: "typescript",
  xml: "xml",
  yaml: "yaml",
  yml: "yaml",
  zsh: "bash",
};

/** The highlight.js language for a file, by its name; `null` when the viewer shows it plain. */
export function languageFor(path: string): string | null {
  const name = path.slice(path.lastIndexOf("/") + 1).toLowerCase();
  if (name === "dockerfile" || name.endsWith(".dockerfile"))
    return "dockerfile";
  const dot = name.lastIndexOf(".");
  if (dot < 0) return null;
  return EXTENSION_LANGUAGES[name.slice(dot + 1)] ?? null;
}

/** A run of highlighted text; `className` holds highlight.js scopes such as `hljs-string`. */
export interface CodeSegment {
  text: string;
  className?: string;
}

const ENTITIES: Record<string, string> = {
  "&amp;": "&",
  "&lt;": "<",
  "&gt;": ">",
  "&quot;": '"',
  "&#x27;": "'",
  "&#39;": "'",
};

/**
 * Splits highlight.js output into lines of plain-text segments, so the viewer renders text
 * nodes instead of HTML. A scope that spans lines (a block comment) is carried onto each line.
 */
export function splitHighlighted(html: string): CodeSegment[][] {
  const lines: CodeSegment[][] = [[]];
  const open: string[] = [];
  const push = (text: string) => {
    if (!text) return;
    const className = open.join(" ") || undefined;
    lines[lines.length - 1]!.push(className ? { text, className } : { text });
  };
  for (const part of html.split(/(<span class="[^"]*">|<\/span>)/)) {
    const start = /^<span class="([^"]*)">$/.exec(part);
    if (start) {
      open.push(start[1]!);
    } else if (part === "</span>") {
      open.pop();
    } else {
      const text = part.replace(
        /&(?:amp|lt|gt|quot|#x27|#39);/g,
        (e) => ENTITIES[e]!,
      );
      text.split("\n").forEach((piece, index) => {
        if (index > 0) lines.push([]);
        push(piece);
      });
    }
  }
  return lines;
}

export function errorText(error: unknown): string {
  return error instanceof Error ? error.message : "Could not read the project.";
}

/** A blob as a `data:` URL, which the page's CSP lets an image show. */
export function blobDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () =>
      reject(reader.error ?? new Error("Could not read the image."));
    reader.readAsDataURL(blob);
  });
}
