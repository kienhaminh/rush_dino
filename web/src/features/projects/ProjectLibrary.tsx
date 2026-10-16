import {
  useQuery,
  useQueryClient,
  type UseQueryResult,
} from "@tanstack/react-query";
import { useState } from "react";
import {
  ArrowLeft,
  ChevronRight,
  FileText,
  Folder,
  LoaderCircle,
  RefreshCw,
  Search,
} from "lucide-react";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Badge } from "@/components/ui/badge";
import { Button, buttonVariants } from "@/components/ui/button";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from "@/components/ui/input-group";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { EmptyState, ErrorNotice } from "../../components/AsyncContent";
import { DocumentMarkdown } from "./DocumentMarkdown";
import { SpecReviewPanel } from "./ProjectSpecs";
import {
  libraryApi,
  libraryKeys,
  type LibraryUpload,
  type LibraryUploadContent,
} from "./library-api";
import { specKeys, specsApi, type SpecSummary } from "./specs-api";

import { ProjectDocumentTree, ProjectDocumentReader } from "./ProjectDocuments";
import { documentKey, type ProjectDocument } from "./library-api";
import "./ProjectLibrary.css";

type ProjectLibraryProps = {
  projectId: string;
  initialSlug?: string;
  onCloseSpec?: () => void;
};

type LibraryFilter = "files" | "all" | "specs" | "needs-review" | "uploads";
type LibrarySelection =
  | { kind: "spec"; key: string }
  | { kind: "upload"; key: string }
  | { kind: "document"; key: string };

const FILTERS: { value: LibraryFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "files", label: "Project files" },
  { value: "specs", label: "Specs" },
  { value: "needs-review", label: "Needs review" },
  { value: "uploads", label: "Uploads" },
];

export function ProjectLibrary(props: ProjectLibraryProps) {
  return <ProjectLibraryContent key={props.projectId} {...props} />;
}

function ProjectLibraryContent({
  projectId,
  initialSlug,
  onCloseSpec,
}: ProjectLibraryProps) {
  const queryClient = useQueryClient();
  const [filter, setFilter] = useState<LibraryFilter>("all");
  const [search, setSearch] = useState("");
  const [localLinkMessage, setLocalLinkMessage] = useState<string | null>(null);
  const [selectionState, setSelectionState] = useState<{
    initialSlug: string | undefined;
    selection: LibrarySelection | null;
  }>(() => ({
    initialSlug,
    selection: initialSlug ? { kind: "spec", key: initialSlug } : null,
  }));
  const selection =
    selectionState.initialSlug === initialSlug
      ? selectionState.selection
      : initialSlug
        ? { kind: "spec" as const, key: initialSlug }
        : null;

  const specsQuery = useQuery({
    queryKey: specKeys.list(projectId),
    queryFn: ({ signal }) => specsApi.list(projectId, signal),
    enabled: !!projectId,
    staleTime: 5_000,
    refetchInterval: 15_000,
    refetchIntervalInBackground: false,
  });
  const uploadsQuery = useQuery({
    queryKey: libraryKeys.uploads(projectId),
    queryFn: ({ signal }) => libraryApi.uploads(projectId, signal),
    enabled: !!projectId,
    refetchInterval: 10_000,
    refetchIntervalInBackground: false,
  });

  const documentsQuery = useQuery({
    queryKey: libraryKeys.documents(projectId),
    queryFn: ({ signal }) => libraryApi.documents(projectId, signal),
    enabled: !!projectId,
    staleTime: 5_000,
  });
  const selectedDocument =
    selection?.kind === "document"
      ? (documentsQuery.data?.items.find(
          (document) => documentKey(document) === selection.key,
        ) ?? null)
      : null;
  const documentContentQuery = useQuery({
    queryKey: libraryKeys.documentContent(
      projectId,
      selectedDocument?.root ?? "",
      selectedDocument?.path ?? "",
    ),
    queryFn: ({ signal }) =>
      libraryApi.documentContent(
        projectId,
        selectedDocument!.root,
        selectedDocument!.path,
        signal,
      ),
    enabled: selectedDocument !== null,
  });

  const selectedUploadName =
    selection?.kind === "upload" ? selection.key : null;
  const contentQuery = useQuery({
    queryKey: libraryKeys.uploadContent(projectId, selectedUploadName ?? ""),
    queryFn: ({ signal }) =>
      libraryApi.uploadContent(projectId, selectedUploadName ?? "", signal),
    enabled: selectedUploadName !== null,
  });

  const specs = specsQuery.data?.items ?? [];
  const uploads = uploadsQuery.data?.items ?? [];
  const selectedUpload =
    selection?.kind === "upload"
      ? (uploads.find((upload) => upload.name === selection.key) ?? null)
      : null;
  const needle = search.trim().toLocaleLowerCase();
  const matchesSearch = (value: string) =>
    !needle || value.toLocaleLowerCase().includes(needle);
  const visibleSpecs =
    filter === "uploads" || filter === "files"
      ? []
      : specs.filter((spec) => {
          if (filter === "needs-review" && spec.openState !== "submitted") {
            return false;
          }
          return matchesSearch(`${spec.title} ${spec.slug} ${spec.path}`);
        });
  const visibleUploads =
    filter === "specs" || filter === "needs-review" || filter === "files"
      ? []
      : uploads.filter((upload) => matchesSearch(upload.name));
  const documents = documentsQuery.data?.items ?? [];
  const visibleDocuments =
    filter === "all" || filter === "files"
      ? documents.filter((document) =>
          matchesSearch(`${document.rootName} ${document.path}`),
        )
      : [];
  const totalCount = specs.length + uploads.length + documents.length;
  const submittedCount = specs.filter(
    (spec) => spec.openState === "submitted",
  ).length;
  const anyPending =
    specsQuery.isPending || uploadsQuery.isPending || documentsQuery.isPending;
  const noDataYet =
    !specsQuery.data && !uploadsQuery.data && !documentsQuery.data;
  const missingQueryPending =
    (!specsQuery.data && specsQuery.isPending) ||
    (!uploadsQuery.data && uploadsQuery.isPending) ||
    (!documentsQuery.data && documentsQuery.isPending);
  const failedWithoutData =
    (!specsQuery.data && specsQuery.isError) ||
    (!uploadsQuery.data && uploadsQuery.isError) ||
    (!documentsQuery.data && documentsQuery.isError);
  const visibleCount =
    visibleSpecs.length + visibleUploads.length + visibleDocuments.length;
  const noResultsQuery =
    needle && visibleCount === 0 && !missingQueryPending && !failedWithoutData
      ? search.trim()
      : null;
  const refreshList = () =>
    queryClient.invalidateQueries({
      queryKey: specKeys.list(projectId),
      exact: true,
    });
  const refreshLibrary = async () => {
    await Promise.all([
      specsQuery.refetch(),
      uploadsQuery.refetch(),
      documentsQuery.refetch(),
      ...(selectedDocument ? [documentContentQuery.refetch()] : []),
      ...(selectedUploadName ? [contentQuery.refetch()] : []),
      ...(selection?.kind === "spec"
        ? [
            queryClient.invalidateQueries({
              queryKey: specKeys.detail(projectId, selection.key),
              exact: true,
            }),
          ]
        : []),
    ]);
  };
  const setSelection = (next: LibrarySelection | null) => {
    setLocalLinkMessage(null);
    setSelectionState({ initialSlug, selection: next });
  };
  const selectLinkedDocument = (document: ProjectDocument) => {
    setSearch("");
    setSelection({ kind: "document", key: documentKey(document) });
  };
  const closeSelection = () => {
    if (selection?.kind === "spec") onCloseSpec?.();
    setSelection(null);
  };

  return (
    <section
      aria-labelledby="project-library-heading"
      className="project-library"
    >
      <header className="project-library-header">
        <div>
          <div className="project-library-title-line">
            <h2 id="project-library-heading">Documents</h2>
            <Badge variant="secondary" aria-label={`${totalCount} documents`}>
              {totalCount}
            </Badge>
          </div>
          <p className="project-library-description">
            Markdown from project folders, Specs and uploaded documents.
          </p>
        </div>
        <div className="project-library-toolbar">
          <Tabs
            value={filter}
            onValueChange={(value) => setFilter(value as LibraryFilter)}
          >
            <TabsList
              aria-label="Filter Library"
              className="project-library-filters"
            >
              {FILTERS.map((item) => {
                const count =
                  item.value === "all"
                    ? totalCount
                    : item.value === "files"
                      ? documents.length
                      : item.value === "specs"
                        ? specs.length
                        : item.value === "needs-review"
                          ? submittedCount
                          : uploads.length;
                return (
                  <TabsTrigger
                    key={item.value}
                    value={item.value}
                    className="project-library-filter"
                  >
                    {item.label}
                    <span className="project-library-filter-count">
                      {count}
                    </span>
                  </TabsTrigger>
                );
              })}
            </TabsList>
          </Tabs>
          <div className="project-library-controls">
            <InputGroup className="project-library-search">
              <InputGroupAddon>
                <Search aria-hidden="true" />
              </InputGroupAddon>
              <InputGroupInput
                aria-label="Search the Library"
                placeholder="Search the Library"
                value={search}
                onChange={(event) => setSearch(event.currentTarget.value)}
              />
            </InputGroup>
            <Button
              type="button"
              variant="outline"
              size="icon"
              aria-label="Refresh Library"
              title="Refresh Library"
              disabled={
                specsQuery.isFetching ||
                uploadsQuery.isFetching ||
                contentQuery.isFetching ||
                documentsQuery.isFetching ||
                documentContentQuery.isFetching
              }
              onClick={() => void refreshLibrary()}
            >
              <RefreshCw
                aria-hidden="true"
                className={
                  specsQuery.isFetching ||
                  uploadsQuery.isFetching ||
                  documentsQuery.isFetching
                    ? "animate-spin"
                    : undefined
                }
              />
            </Button>
          </div>
        </div>
      </header>

      {specsQuery.isError ? (
        <LibraryQueryFailure
          label="Specs"
          error={specsQuery.error}
          hasData={specsQuery.data !== undefined}
          retry={() => void specsQuery.refetch()}
        />
      ) : null}
      {uploadsQuery.isError ? (
        <LibraryQueryFailure
          label="Uploads"
          error={uploadsQuery.error}
          hasData={uploadsQuery.data !== undefined}
          retry={() => void uploadsQuery.refetch()}
        />
      ) : null}

      {documentsQuery.isError ? (
        <LibraryQueryFailure
          label="Project files"
          error={documentsQuery.error}
          hasData={documentsQuery.data !== undefined}
          retry={() => void documentsQuery.refetch()}
        />
      ) : null}
      {documentsQuery.data?.warnings.map((warning, index) => (
        <p key={index} role="status" className="text-sm text-muted-foreground">
          {warning}
        </p>
      ))}
      {documentsQuery.data?.truncated ? (
        <p role="status" className="text-sm text-muted-foreground">
          The scan reached its limit. Showing the documents found so far.
        </p>
      ) : null}
      <div
        className={`project-library-reader-layout${visibleCount === 0 && !selection ? " is-empty" : ""}`}
      >
        {visibleCount > 0 || selection ? (
          <LibraryFolderTree
            documents={visibleDocuments}
            documentsPending={documentsQuery.isPending}
            showDocuments={filter === "all" || filter === "files"}
            specs={visibleSpecs}
            uploads={visibleUploads}
            selected={selection}
            onSelect={setSelection}
            filter={filter}
            hasSearch={needle.length > 0}
            noResultsQuery={noResultsQuery}
            specsPending={specsQuery.isPending}
            uploadsPending={uploadsQuery.isPending}
            specsUnavailable={!specsQuery.data && specsQuery.isError}
            uploadsUnavailable={!uploadsQuery.data && uploadsQuery.isError}
          />
        ) : null}
        <div className="project-library-reader">
          {localLinkMessage ? (
            <p className="project-library-link-notice" role="status">
              {localLinkMessage}
            </p>
          ) : null}
          {noResultsQuery && selection ? (
            <p className="project-library-link-notice" role="status">
              No results for “{noResultsQuery}”. The current reader selection is
              outside these results. Clear the search or choose a matching
              result.
            </p>
          ) : null}
          {selection?.kind === "spec" ? (
            <SpecReviewPanel
              key={`${projectId}/${selection.key}`}
              projectId={projectId}
              slug={selection.key}
              close={closeSelection}
              refreshList={refreshList}
            />
          ) : selection?.kind === "upload" ? (
            <UploadReader
              name={selection.key}
              upload={selectedUpload}
              query={contentQuery}
              onBack={closeSelection}
            />
          ) : selection?.kind === "document" ? (
            <ProjectDocumentReader
              document={selectedDocument}
              documents={documents}
              query={documentContentQuery}
              pendingList={documentsQuery.isPending}
              onSelectDocument={selectLinkedDocument}
              onUnsupportedLocalLink={setLocalLinkMessage}
            />
          ) : noDataYet && anyPending ? (
            <LoadingLibrary />
          ) : (
            <div className="project-library-empty-pane" role="status">
              {missingQueryPending ? (
                <LoadingLibrary label="Loading remaining documents…" />
              ) : null}
              {noResultsQuery ? (
                missingQueryPending ? null : (
                  <EmptyState
                    title={`No results for “${noResultsQuery}”`}
                    description="Try another search term or filter."
                  />
                )
              ) : totalCount === 0 ? (
                failedWithoutData || missingQueryPending ? null : (
                  <EmptyState
                    title="No documents yet"
                    description="Link a project folder to discover Markdown files, or add Specs and uploads."
                  />
                )
              ) : visibleCount === 0 ? (
                missingQueryPending ? null : (
                  <EmptyState
                    title="No documents match"
                    description="Try another filter or search term."
                  />
                )
              ) : missingQueryPending ? null : (
                <EmptyState
                  title="Select a document"
                  description="Choose a document from the folder tree to read it here."
                />
              )}
            </div>
          )}
        </div>
      </div>
    </section>
  );
}

function LibraryFolderTree({
  documents,
  documentsPending,
  showDocuments,
  specs,
  uploads,
  selected,
  onSelect,
  filter,
  hasSearch,
  noResultsQuery,
  specsPending,
  uploadsPending,
  specsUnavailable,
  uploadsUnavailable,
}: {
  documents: ProjectDocument[];
  documentsPending: boolean;
  showDocuments: boolean;
  specs: SpecSummary[];
  uploads: LibraryUpload[];
  selected: LibrarySelection | null;
  onSelect: (selection: LibrarySelection) => void;
  filter: LibraryFilter;
  hasSearch: boolean;
  noResultsQuery: string | null;
  specsPending: boolean;
  uploadsPending: boolean;
  specsUnavailable: boolean;
  uploadsUnavailable: boolean;
}) {
  const [openFolders, setOpenFolders] = useState({
    specs: true,
    retired: true,
    uploads: true,
  });
  const retiredSpecs = specs.filter((spec) => spec.retiredAt);
  const activeSpecs = specs.filter((spec) => !spec.retiredAt);
  const showSpecs = hasSearch
    ? specs.length > 0
    : (filter === "all" &&
        (specs.length > 0 || specsPending || specsUnavailable)) ||
      filter === "specs" ||
      filter === "needs-review";
  const showUploads = hasSearch
    ? uploads.length > 0
    : (filter === "all" &&
        (uploads.length > 0 || uploadsPending || uploadsUnavailable)) ||
      filter === "uploads";
  const filteredTree = filter !== "all" || hasSearch;
  const forceSpecsOpen =
    (!hasSearch && (filter === "specs" || filter === "needs-review")) ||
    (hasSearch && specs.length > 0);
  const forceRetiredOpen = filteredTree && retiredSpecs.length > 0;
  const forceUploadsOpen =
    (!hasSearch && filter === "uploads") || (hasSearch && uploads.length > 0);

  return (
    <ScrollArea
      className="project-library-outline-scroll"
      viewportProps={{ className: "project-library-outline-viewport" }}
    >
      <nav className="project-library-outline" aria-label="Library documents">
        <ul className="project-library-tree-list">
          {noResultsQuery ? (
            <li role="status" className="project-library-tree-placeholder">
              No results for “{noResultsQuery}”.
            </li>
          ) : null}
          {showDocuments ? (
            <ProjectDocumentTree
              documents={documents}
              pending={documentsPending}
              selected={selected?.kind === "document" ? selected.key : null}
              forceOpen={hasSearch || filter === "files"}
              onSelect={(document) =>
                onSelect({ kind: "document", key: documentKey(document) })
              }
            />
          ) : null}
          {showSpecs ? (
            <li>
              <details
                open={openFolders.specs || forceSpecsOpen}
                onToggle={(event) => {
                  const open = event.currentTarget.open;
                  if (forceSpecsOpen) return;
                  setOpenFolders((previous) => ({
                    ...previous,
                    specs: open,
                  }));
                }}
                className="project-library-tree-folder"
              >
                <summary
                  data-slot="button"
                  className={buttonVariants({ variant: "ghost" })}
                  aria-label="Library folder specs/"
                  onClick={(event) => {
                    if (forceSpecsOpen) event.preventDefault();
                  }}
                >
                  <ChevronRight
                    aria-hidden="true"
                    className="project-library-tree-chevron"
                  />
                  <Folder
                    aria-hidden="true"
                    className="project-library-tree-folder-icon"
                  />
                  <span className="project-library-tree-name">specs</span>
                  <span
                    className="project-library-tree-count"
                    aria-label={`${specs.length} documents`}
                  >
                    {specs.length}
                  </span>
                </summary>
                <ul className="project-library-tree-children">
                  {activeSpecs.map((spec) => (
                    <li key={spec.slug}>
                      <SpecRow
                        spec={spec}
                        selected={
                          selected?.kind === "spec" &&
                          selected.key === spec.slug
                        }
                        onOpen={() =>
                          onSelect({ kind: "spec", key: spec.slug })
                        }
                      />
                    </li>
                  ))}
                  {retiredSpecs.length ? (
                    <li>
                      <details
                        open={openFolders.retired || forceRetiredOpen}
                        onToggle={(event) => {
                          const open = event.currentTarget.open;
                          if (forceRetiredOpen) return;
                          setOpenFolders((previous) => ({
                            ...previous,
                            retired: open,
                          }));
                        }}
                        className="project-library-tree-folder"
                      >
                        <summary
                          data-slot="button"
                          className={buttonVariants({ variant: "ghost" })}
                          aria-label="Library folder retired/"
                          onClick={(event) => {
                            if (forceRetiredOpen) event.preventDefault();
                          }}
                        >
                          <ChevronRight
                            aria-hidden="true"
                            className="project-library-tree-chevron"
                          />
                          <Folder
                            aria-hidden="true"
                            className="project-library-tree-folder-icon"
                          />
                          <span className="project-library-tree-name">
                            retired
                          </span>
                          <span
                            className="project-library-tree-count"
                            aria-label={`${retiredSpecs.length} documents`}
                          >
                            {retiredSpecs.length}
                          </span>
                        </summary>
                        <ul className="project-library-tree-children">
                          {retiredSpecs.map((spec) => (
                            <li key={spec.slug}>
                              <SpecRow
                                spec={spec}
                                selected={
                                  selected?.kind === "spec" &&
                                  selected.key === spec.slug
                                }
                                onOpen={() =>
                                  onSelect({
                                    kind: "spec",
                                    key: spec.slug,
                                  })
                                }
                              />
                            </li>
                          ))}
                        </ul>
                      </details>
                    </li>
                  ) : null}
                  {activeSpecs.length + retiredSpecs.length === 0 ? (
                    <li className="project-library-tree-placeholder">
                      {specsPending ? (
                        <SmallLoading label="Loading Specs…" />
                      ) : specsUnavailable ? (
                        "Specs unavailable"
                      ) : specs.length > 0 || hasSearch || filter !== "all" ? (
                        "No matching Specs"
                      ) : (
                        "No Specs yet"
                      )}
                    </li>
                  ) : null}
                </ul>
              </details>
            </li>
          ) : null}
          {showUploads ? (
            <li>
              <details
                open={openFolders.uploads || forceUploadsOpen}
                onToggle={(event) => {
                  const open = event.currentTarget.open;
                  if (forceUploadsOpen) return;
                  setOpenFolders((previous) => ({
                    ...previous,
                    uploads: open,
                  }));
                }}
                className="project-library-tree-folder"
              >
                <summary
                  data-slot="button"
                  className={buttonVariants({ variant: "ghost" })}
                  aria-label="Library folder uploads/"
                  onClick={(event) => {
                    if (forceUploadsOpen) event.preventDefault();
                  }}
                >
                  <ChevronRight
                    aria-hidden="true"
                    className="project-library-tree-chevron"
                  />
                  <Folder
                    aria-hidden="true"
                    className="project-library-tree-folder-icon"
                  />
                  <span className="project-library-tree-name">uploads</span>
                  <span
                    className="project-library-tree-count"
                    aria-label={`${uploads.length} documents`}
                  >
                    {uploads.length}
                  </span>
                </summary>
                <ul className="project-library-tree-children">
                  {uploads.map((upload) => (
                    <li key={upload.name}>
                      <UploadRow
                        upload={upload}
                        selected={
                          selected?.kind === "upload" &&
                          selected.key === upload.name
                        }
                        onOpen={() =>
                          onSelect({ kind: "upload", key: upload.name })
                        }
                      />
                    </li>
                  ))}
                  {uploads.length === 0 ? (
                    <li className="project-library-tree-placeholder">
                      {uploadsPending ? (
                        <SmallLoading label="Loading uploads…" />
                      ) : uploadsUnavailable ? (
                        "Uploads unavailable"
                      ) : uploads.length > 0 ||
                        hasSearch ||
                        filter !== "all" ? (
                        "No matching uploads"
                      ) : (
                        "No uploads yet"
                      )}
                    </li>
                  ) : null}
                </ul>
              </details>
            </li>
          ) : null}
        </ul>
      </nav>
    </ScrollArea>
  );
}

function SpecRow({
  spec,
  selected,
  onOpen,
}: {
  spec: SpecSummary;
  selected: boolean;
  onOpen: () => void;
}) {
  return (
    <Button
      type="button"
      variant="ghost"
      className={`project-library-row is-compact${selected ? " is-selected" : ""}`}
      onClick={onOpen}
      aria-label={`Open Spec ${spec.title}`}
      aria-current={selected ? "page" : undefined}
    >
      <FileText aria-hidden="true" className="project-library-row-icon" />
      <span className="project-library-row-copy">
        <span className="project-library-row-heading">
          <span className="project-library-row-title">{spec.title}</span>
          {spec.openState === "submitted" ? (
            <Badge variant="outline">Needs review</Badge>
          ) : spec.openState === "draft" ? (
            <Badge variant="secondary">Draft</Badge>
          ) : null}
          {spec.retiredAt ? <Badge variant="secondary">Retired</Badge> : null}
          {spec.drift > 0 ? (
            <Badge variant="destructive">Drift ×{spec.drift}</Badge>
          ) : null}
        </span>
        <span className="project-library-row-subtitle is-filename">
          {specFilename(spec)}
        </span>
      </span>
    </Button>
  );
}

function UploadRow({
  upload,
  selected,
  onOpen,
}: {
  upload: LibraryUpload;
  selected: boolean;
  onOpen: () => void;
}) {
  return (
    <Button
      type="button"
      variant="ghost"
      className={`project-library-row is-compact${selected ? " is-selected" : ""}`}
      onClick={onOpen}
      aria-label={`Open upload ${upload.name}`}
      aria-current={selected ? "page" : undefined}
    >
      <FileText aria-hidden="true" className="project-library-row-icon" />
      <span className="project-library-row-copy">
        <span className="project-library-row-title">{upload.name}</span>
        <span className="project-library-row-subtitle">
          <span>{formatBytes(upload.bytes)}</span>
          <span aria-hidden="true">·</span>
          <span>Uploaded {formatDate(upload.uploadedAt)}</span>
        </span>
      </span>
    </Button>
  );
}

function UploadReader({
  name,
  upload,
  query,
  onBack,
}: {
  name: string;
  upload: LibraryUpload | null;
  query: UseQueryResult<LibraryUploadContent>;
  onBack: () => void;
}) {
  return (
    <article className="project-library-upload-reader project-upload-reader">
      <div className="project-library-upload-heading">
        <Button
          type="button"
          variant="ghost"
          size="sm"
          onClick={onBack}
          aria-label="Back to documents"
        >
          <ArrowLeft data-icon="inline-start" aria-hidden="true" />
          Back to documents
        </Button>
        <h2 className="project-library-upload-title">
          {upload?.name ?? query.data?.name ?? name}
        </h2>
        <div className="project-library-upload-meta">
          <span>Read-only extracted text</span>
          {upload ? (
            <>
              <span aria-hidden="true">·</span>
              <span>{formatBytes(upload.bytes)} original file</span>
              <span aria-hidden="true">·</span>
              <span>Uploaded {formatDate(upload.uploadedAt)}</span>
            </>
          ) : null}
        </div>
      </div>
      <div className="project-library-upload-content">
        {query.isPending ? (
          <LoadingLibrary label="Loading document…" />
        ) : query.error ? (
          <div className="project-library-content-error">
            <ErrorNotice error={query.error} />
            <Button
              type="button"
              variant="outline"
              onClick={() => void query.refetch()}
            >
              Try again
            </Button>
          </div>
        ) : query.data ? (
          query.data.text.trim() ? (
            isMarkdown(query.data.name) ? (
              <DocumentMarkdown content={query.data.text} />
            ) : (
              <pre className="project-library-plain-text">
                {query.data.text}
              </pre>
            )
          ) : (
            <p className="project-library-empty-content">
              No extracted text is available for this upload.
            </p>
          )
        ) : null}
      </div>
    </article>
  );
}

function LibraryQueryFailure({
  label,
  error,
  hasData,
  retry,
}: {
  label: string;
  error: unknown;
  hasData: boolean;
  retry: () => void;
}) {
  return (
    <div className="project-library-query-failure">
      <div>
        <p className="project-library-query-failure-title">
          {hasData ? `Showing saved ${label}` : `${label} could not be loaded`}
        </p>
        <ErrorNotice error={error} />
      </div>
      <Button type="button" size="sm" variant="outline" onClick={retry}>
        Try again
      </Button>
    </div>
  );
}

function LoadingLibrary({ label = "Loading Library…" }: { label?: string }) {
  return (
    <div className="project-library-loading" role="status">
      <LoaderCircle aria-hidden="true" className="size-4 animate-spin" />
      {label}
    </div>
  );
}

function SmallLoading({ label }: { label: string }) {
  return (
    <div className="project-library-small-loading" role="status">
      <LoaderCircle aria-hidden="true" className="size-3.5 animate-spin" />
      {label}
    </div>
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

function specFilename(spec: SpecSummary): string {
  if (spec.retiredAt) return `${spec.slug}.md`;
  if (spec.current !== null) return `${spec.slug}.md`;
  if (spec.openState) return `${spec.slug}.draft.md`;
  return `${spec.slug}.md`;
}
