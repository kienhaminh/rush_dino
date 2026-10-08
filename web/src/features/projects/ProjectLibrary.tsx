import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { FileText, LoaderCircle, RefreshCw, Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from "@/components/ui/input-group";
import { EmptyState, ErrorNotice } from "../../components/AsyncContent";
import { MarkdownContent } from "../chat/MarkdownContent";
import { libraryApi, libraryKeys, type LibraryUpload } from "./library-api";

export function ProjectLibrary({ projectId }: { projectId: string }) {
  return <ProjectLibraryContent key={projectId} projectId={projectId} />;
}

function ProjectLibraryContent({ projectId }: { projectId: string }) {
  const [search, setSearch] = useState("");
  const [selectedName, setSelectedName] = useState<string | null>(null);
  const uploadsQuery = useQuery({
    queryKey: libraryKeys.uploads(projectId),
    queryFn: ({ signal }) => libraryApi.uploads(projectId, signal),
    refetchInterval: 10_000,
    refetchIntervalInBackground: false,
  });
  const contentQuery = useQuery({
    queryKey: libraryKeys.uploadContent(projectId, selectedName ?? ""),
    queryFn: ({ signal }) =>
      libraryApi.uploadContent(projectId, selectedName ?? "", signal),
    enabled: selectedName !== null,
  });
  const uploads = uploadsQuery.data?.items ?? [];
  const needle = search.trim().toLocaleLowerCase();
  const shown = needle
    ? uploads.filter((upload) =>
        upload.name.toLocaleLowerCase().includes(needle),
      )
    : uploads;
  const selected = uploads.find((upload) => upload.name === selectedName);

  return (
    <section
      aria-labelledby="project-library-heading"
      className="flex flex-col gap-4"
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <div className="flex items-center gap-2">
            <h2 id="project-library-heading" className="text-lg font-semibold">
              Uploads
            </h2>
            {uploads.length > 0 ? (
              <span className="text-xs text-muted-foreground">
                {uploads.length}
              </span>
            ) : null}
          </div>
          <p className="mt-1 text-sm text-muted-foreground">
            Documents added from the desktop app. Open an upload to read its
            extracted text.
          </p>
        </div>
        <div className="flex w-full flex-wrap items-center gap-2 sm:w-auto">
          <InputGroup className="min-w-52 flex-1 sm:w-64 sm:flex-none">
            <InputGroupAddon>
              <Search aria-hidden="true" />
            </InputGroupAddon>
            <InputGroupInput
              aria-label="Search uploads"
              placeholder="Search uploads"
              value={search}
              onChange={(event) => setSearch(event.currentTarget.value)}
            />
          </InputGroup>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={uploadsQuery.isFetching}
            onClick={() => void uploadsQuery.refetch()}
          >
            <RefreshCw data-icon="inline-start" />
            {uploadsQuery.isFetching ? "Refreshing…" : "Refresh"}
          </Button>
        </div>
      </div>

      {uploadsQuery.isPending ? (
        <div
          className="flex min-h-28 items-center justify-center gap-2 text-sm text-muted-foreground"
          role="status"
        >
          <LoaderCircle aria-hidden="true" className="size-4 animate-spin" />
          Loading uploads…
        </div>
      ) : uploadsQuery.error && !uploadsQuery.data ? (
        <div className="flex flex-col gap-3">
          <ErrorNotice error={uploadsQuery.error} />
          <Button
            type="button"
            variant="outline"
            onClick={() => void uploadsQuery.refetch()}
          >
            Try again
          </Button>
        </div>
      ) : (
        <div className="flex flex-col gap-3">
          {uploadsQuery.error ? (
            <ErrorNotice error={uploadsQuery.error} />
          ) : null}
          {uploads.length === 0 ? (
            <EmptyState
              title="No uploaded documents yet"
              description="Add supported documents from the RushDino desktop app. RushDino keeps the original and extracted text in this Project’s Library."
            />
          ) : shown.length === 0 ? (
            <EmptyState
              title="No uploads match"
              description="Try another file name."
            />
          ) : (
            <div className="divide-y rounded-lg border">
              {shown.map((upload) => (
                <UploadRow
                  key={upload.name}
                  upload={upload}
                  onOpen={() => setSelectedName(upload.name)}
                />
              ))}
            </div>
          )}
        </div>
      )}

      <Dialog
        open={selectedName !== null}
        onOpenChange={(open) => {
          if (!open) setSelectedName(null);
        }}
      >
        <DialogContent className="grid max-h-[85vh] max-w-3xl grid-rows-[auto_minmax(0,1fr)] gap-0 overflow-hidden p-0">
          <DialogHeader className="border-b px-5 py-4 pr-12">
            <DialogTitle className="break-all">
              {selected?.name ?? contentQuery.data?.name ?? "Uploaded document"}
            </DialogTitle>
            <DialogDescription>
              Read-only extracted text from this Project upload.
              {selected ? ` ${formatBytes(selected.bytes)} original file.` : ""}
            </DialogDescription>
          </DialogHeader>
          <div className="min-h-0 overflow-y-auto p-5">
            {contentQuery.isPending ? (
              <div
                className="flex min-h-40 items-center justify-center gap-2 text-sm text-muted-foreground"
                role="status"
              >
                <LoaderCircle
                  aria-hidden="true"
                  className="size-4 animate-spin"
                />
                Loading document…
              </div>
            ) : contentQuery.error ? (
              <div className="flex flex-col gap-3">
                <ErrorNotice error={contentQuery.error} />
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => void contentQuery.refetch()}
                >
                  Try again
                </Button>
              </div>
            ) : contentQuery.data ? (
              isMarkdown(contentQuery.data.name) ? (
                <MarkdownContent content={contentQuery.data.text} />
              ) : (
                <pre className="max-w-full overflow-x-auto whitespace-pre-wrap break-words font-sans text-sm leading-relaxed">
                  {contentQuery.data.text}
                </pre>
              )
            ) : null}
          </div>
        </DialogContent>
      </Dialog>
    </section>
  );
}

function UploadRow({
  upload,
  onOpen,
}: {
  upload: LibraryUpload;
  onOpen: () => void;
}) {
  return (
    <Button
      type="button"
      variant="ghost"
      className="h-auto w-full justify-start rounded-none px-3 py-3 text-left first:rounded-t-lg last:rounded-b-lg"
      onClick={onOpen}
    >
      <FileText data-icon="inline-start" aria-hidden="true" />
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium text-foreground">
          {upload.name}
        </span>
        <span className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs font-normal text-muted-foreground">
          <span>{formatBytes(upload.bytes)}</span>
          <span aria-hidden="true">·</span>
          <span>Uploaded {formatDate(upload.uploadedAt)}</span>
        </span>
      </span>
      <span className="shrink-0 text-xs text-muted-foreground">Open</span>
    </Button>
  );
}

function isMarkdown(name: string): boolean {
  return /\.(md|markdown)$/i.test(name);
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let size = bytes;
  let unit = -1;
  do {
    size /= 1024;
    unit += 1;
  } while (size >= 1024 && unit < units.length - 1);
  return `${size.toFixed(size < 10 ? 1 : 0)} ${units[unit]}`;
}

function formatDate(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.valueOf())) return "Date unavailable";
  return new Intl.DateTimeFormat(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(date);
}
