import { useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ChevronRight, FileText, Folder } from "lucide-react";
import { cn } from "cn";
import { Input } from "@/components/ui/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import {
  MarkdownContent,
  MarkdownImageProvider,
} from "@/components/conversation/MarkdownContent";
import { buildApi, buildKeys, type BuildFileTree } from "../api";
import {
  buildTree,
  docFiles,
  isImage,
  isMarkdown,
  languageFor,
  parsePatch,
  resolveProjectPath,
  sizeText,
  type CodeSegment,
  type TreeNode,
  blobDataUrl,
  errorText,
} from "./buildFiles";

export function Note({ children }: { children: React.ReactNode }) {
  return <p className="px-1 py-2 text-sm text-muted-foreground">{children}</p>;
}

/** The project's file tree, folders collapsed until opened; a filter narrows it to matches. */
export function FileTreeView({
  tree,
  onOpen,
}: {
  tree: BuildFileTree;
  onOpen: (path: string) => void;
}) {
  const [filter, setFilter] = useState("");
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const query = filter.trim().toLowerCase();
  const nodes = useMemo(
    () =>
      buildTree(
        query
          ? tree.files.filter((f) => f.toLowerCase().includes(query))
          : tree.files,
      ),
    [tree.files, query],
  );
  const toggle = (path: string) =>
    setOpen((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });

  return (
    <div className="flex flex-col gap-2">
      <Input
        aria-label="Filter files"
        placeholder="Filter files"
        value={filter}
        onChange={(event) => setFilter(event.target.value)}
      />
      {nodes.length === 0 ? (
        <Note>
          {query ? "No file matches." : "The project folder is empty."}
        </Note>
      ) : (
        <ul role="tree" aria-label="Project files" className="flex flex-col">
          {nodes.map((node) => (
            <TreeItem
              key={node.path}
              node={node}
              isOpen={(path) => Boolean(query) || open.has(path)}
              onToggle={toggle}
              onOpen={onOpen}
            />
          ))}
        </ul>
      )}
      {tree.truncated ? (
        <Note>
          Only the first {tree.files.length.toLocaleString()} files are listed.
        </Note>
      ) : null}
    </div>
  );
}

function TreeItem({
  node,
  isOpen,
  onToggle,
  onOpen,
}: {
  node: TreeNode;
  isOpen: (path: string) => boolean;
  onToggle: (path: string) => void;
  onOpen: (path: string) => void;
}) {
  const folder = Boolean(node.children);
  const expanded = folder && isOpen(node.path);
  return (
    <li role="treeitem" aria-expanded={folder ? expanded : undefined}>
      <button
        type="button"
        onClick={() => (folder ? onToggle(node.path) : onOpen(node.path))}
        className="flex h-7 w-full items-center gap-1.5 rounded-md pr-2 pl-1 text-left text-sm text-foreground hover:bg-item"
        title={node.path}
      >
        {folder ? (
          <ChevronRight
            className={cn(
              "size-3.5 shrink-0 text-icon",
              expanded && "rotate-90",
            )}
            aria-hidden="true"
          />
        ) : (
          <span className="size-3.5 shrink-0" aria-hidden="true" />
        )}
        {folder ? (
          <Folder className="size-4 shrink-0 text-icon" aria-hidden="true" />
        ) : (
          <FileText className="size-4 shrink-0 text-icon" aria-hidden="true" />
        )}
        <span className="truncate">{node.name}</span>
      </button>
      {expanded ? (
        <ul role="group" className="flex flex-col pl-3.5">
          {node.children!.map((child) => (
            <TreeItem
              key={child.path}
              node={child}
              isOpen={isOpen}
              onToggle={onToggle}
              onOpen={onOpen}
            />
          ))}
        </ul>
      ) : null}
    </li>
  );
}

/** The project's Markdown files, each opening rendered. */
export function DocsListView({
  tree,
  onOpen,
}: {
  tree: BuildFileTree;
  onOpen: (path: string) => void;
}) {
  const docs = useMemo(() => docFiles(tree.files), [tree.files]);
  if (docs.length === 0)
    return <Note>This project has no Markdown files.</Note>;
  return (
    <ul aria-label="Project docs" className="flex flex-col">
      {docs.map((path) => {
        const slash = path.lastIndexOf("/");
        return (
          <li key={path}>
            <button
              type="button"
              onClick={() => onOpen(path)}
              className="flex w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left hover:bg-item"
            >
              <FileText
                className="size-4 shrink-0 text-icon"
                aria-hidden="true"
              />
              <span className="flex min-w-0 flex-col">
                <span className="truncate text-sm text-foreground">
                  {path.slice(slash + 1)}
                </span>
                {slash > 0 ? (
                  <span className="truncate font-mono text-xs text-subtle-foreground">
                    {path.slice(0, slash)}
                  </span>
                ) : null}
              </span>
            </button>
          </li>
        );
      })}
    </ul>
  );
}

/**
 * One project file: an image, rendered Markdown when `rendered`, otherwise numbered source
 * lines (docs/features/spaces.md, Workspace tabs).
 */
export function FileViewer({
  sessionId,
  path,
  rendered,
}: {
  sessionId: string;
  path: string;
  rendered: boolean;
}) {
  const query = useQuery({
    queryKey: buildKeys.file(sessionId, path),
    queryFn: () => buildApi.getFile(sessionId, path),
  });
  if (query.isPending) return <Note>Reading the file…</Note>;
  if (query.isError) return <Note>{errorText(query.error)}</Note>;
  const file = query.data;
  if (isImage(path))
    return <ImageViewer sessionId={sessionId} path={path} size={file.size} />;
  if (file.binary || file.content === null)
    return (
      <Note>Binary file, {sizeText(file.size)}. It is not shown here.</Note>
    );
  return (
    <div className="flex flex-col gap-2">
      {file.truncated ? (
        <Note>
          Showing the first {sizeText(file.content.length)} of{" "}
          {sizeText(file.size)}.
        </Note>
      ) : null}
      {rendered && isMarkdown(path) ? (
        <MarkdownImageProvider
          value={(src, alt) => {
            const target = resolveProjectPath(path, src);
            return target && isImage(target) ? (
              <ProjectImage
                sessionId={sessionId}
                path={target}
                alt={alt}
                className="my-2 max-w-full rounded-lg ring-1 ring-hair"
              />
            ) : null;
          }}
        >
          <MarkdownContent content={file.content} className="px-1 text-sm" />
        </MarkdownImageProvider>
      ) : (
        <CodeLines text={file.content} language={languageFor(path)} />
      )}
    </div>
  );
}

/**
 * A project image read through the raw route, as a data URL: the page's CSP allows `data:`
 * images and not `blob:` ones, and the session headers rule out a plain `src`.
 */
function useProjectImageUrl(sessionId: string, path: string) {
  const query = useQuery({
    queryKey: buildKeys.raw(sessionId, path),
    queryFn: async ({ signal }) =>
      blobDataUrl(await buildApi.getRawImage(sessionId, path, signal)),
    staleTime: 30_000,
  });
  return {
    url: query.data ?? null,
    error: query.error,
    pending: query.isPending,
  };
}

/** A project image inline in rendered Markdown; its alt text while it loads or if it cannot. */
function ProjectImage({
  sessionId,
  path,
  alt,
  className,
}: {
  sessionId: string;
  path: string;
  alt: string;
  className?: string;
}) {
  const { url } = useProjectImageUrl(sessionId, path);
  if (!url) return <span className="md-image-alt">{alt || "Image"}</span>;
  return <img src={url} alt={alt} title={path} className={className} />;
}

/** One image file on a checkerboard, fitted to the tab or at its own size. */
function ImageViewer({
  sessionId,
  path,
  size,
}: {
  sessionId: string;
  path: string;
  size: number;
}) {
  const { url, error, pending } = useProjectImageUrl(sessionId, path);
  const [fit, setFit] = useState(true);
  const [pixels, setPixels] = useState<{ w: number; h: number } | null>(null);
  if (error) return <Note>{errorText(error)}</Note>;
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center gap-2 px-1 text-xs text-subtle-foreground">
        <span className="min-w-0 flex-1 truncate tabular-nums">
          {pixels ? `${pixels.w} × ${pixels.h} · ` : ""}
          {sizeText(size)}
        </span>
        <ToggleGroup
          aria-label="Image size"
          variant="segmented"
          size="sm"
          spacing={1}
          value={[fit ? "fit" : "actual"]}
          onValueChange={(values) => {
            if (values[0]) setFit(values[0] === "fit");
          }}
        >
          <ToggleGroupItem value="fit">Fit</ToggleGroupItem>
          <ToggleGroupItem value="actual">100%</ToggleGroupItem>
        </ToggleGroup>
      </div>
      <div className="image-checkerboard flex min-h-40 items-center justify-center overflow-auto rounded-lg p-3 ring-1 ring-hair">
        {url ? (
          <img
            src={url}
            alt={path}
            onLoad={(event) =>
              setPixels({
                w: event.currentTarget.naturalWidth,
                h: event.currentTarget.naturalHeight,
              })
            }
            className={cn(
              fit ? "max-h-[70vh] max-w-full object-contain" : "max-w-none",
            )}
          />
        ) : (
          <Note>
            {pending ? "Reading the image…" : "The image is not shown."}
          </Note>
        )}
      </div>
    </div>
  );
}

/** Files larger than this are shown without colours, to keep the viewer quick. */
const MAX_HIGHLIGHT_CHARS = 256 * 1024;

/** `text` split into highlighted lines once highlight.js has loaded, or `null` until then. */
function useHighlighted(
  text: string,
  language: string | null,
): CodeSegment[][] | null {
  const [result, setResult] = useState<{
    text: string;
    language: string;
    lines: CodeSegment[][];
  } | null>(null);
  useEffect(() => {
    if (!language || text.length > MAX_HIGHLIGHT_CHARS) return;
    let live = true;
    import("./highlight")
      .then(({ highlightLines }) => {
        if (live)
          setResult({ text, language, lines: highlightLines(text, language) });
      })
      .catch(() => {
        // Without the highlighter the file stays readable in plain text.
      });
    return () => {
      live = false;
    };
  }, [text, language]);
  return result && result.text === text && result.language === language
    ? result.lines
    : null;
}

function CodeLines({
  text,
  language,
}: {
  text: string;
  language: string | null;
}) {
  const body = text.endsWith("\n") ? text.slice(0, -1) : text;
  const lines = body.split("\n");
  const highlighted = useHighlighted(body, language);
  return (
    <div className="code-syntax overflow-x-auto rounded-lg bg-surface-sunken ring-1 ring-hair">
      <table className="w-max min-w-full border-collapse font-mono text-xs leading-5">
        <tbody>
          {lines.map((line, index) => {
            const segments = highlighted?.[index];
            return (
              <tr key={index}>
                <td className="sticky left-0 bg-surface-sunken px-2 text-right align-top text-subtle-foreground select-none tabular-nums">
                  {index + 1}
                </td>
                <td className="pr-3 pl-2 whitespace-pre text-foreground">
                  {segments && segments.length > 0
                    ? segments.map((segment, at) => (
                        <span key={at} className={segment.className}>
                          {segment.text}
                        </span>
                      ))
                    : line || " "}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

/** One file's diff on the session branch against its base. */
export function DiffViewer({
  sessionId,
  path,
}: {
  sessionId: string;
  path: string;
}) {
  const query = useQuery({
    queryKey: buildKeys.diff(sessionId, path),
    queryFn: () => buildApi.getDiff(sessionId, path),
  });
  const lines = useMemo(
    () => (query.data ? parsePatch(query.data.patch) : []),
    [query.data],
  );
  if (query.isPending) return <Note>Reading the diff…</Note>;
  if (query.isError) return <Note>{errorText(query.error)}</Note>;
  if (lines.length === 0)
    return (
      <Note>
        {query.data.patch.includes("Binary files")
          ? "Binary file changed."
          : "The branch does not change this file."}
      </Note>
    );
  return (
    <div className="flex flex-col gap-2">
      {query.data.truncated ? <Note>The diff is cut at 512 KB.</Note> : null}
      <div className="overflow-x-auto rounded-lg ring-1 ring-hair">
        <table
          aria-label={`Diff of ${path}`}
          className="w-max min-w-full border-collapse font-mono text-xs leading-5"
        >
          <tbody>
            {lines.map((line, index) =>
              line.kind === "hunk" ? (
                <tr key={index} className="bg-item text-subtle-foreground">
                  <td colSpan={3} className="px-2 whitespace-pre">
                    {line.text}
                  </td>
                </tr>
              ) : (
                <tr
                  key={index}
                  className={cn(
                    line.kind === "add" && "bg-success-surface",
                    line.kind === "del" && "bg-danger-surface",
                  )}
                >
                  <td className="w-8 px-1.5 text-right text-subtle-foreground select-none tabular-nums">
                    {line.oldLine ?? ""}
                  </td>
                  <td className="w-8 px-1.5 text-right text-subtle-foreground select-none tabular-nums">
                    {line.newLine ?? ""}
                  </td>
                  <td className="pr-3 pl-1 whitespace-pre text-foreground">
                    <span
                      aria-hidden="true"
                      className={cn(
                        "inline-block w-3 select-none",
                        line.kind === "add" && "text-success",
                        line.kind === "del" && "text-destructive",
                      )}
                    >
                      {line.kind === "add"
                        ? "+"
                        : line.kind === "del"
                          ? "−"
                          : " "}
                    </span>
                    {line.text || " "}
                  </td>
                </tr>
              ),
            )}
          </tbody>
        </table>
      </div>
    </div>
  );
}
