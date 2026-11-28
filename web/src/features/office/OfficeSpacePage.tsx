import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FileText, MoreHorizontal, RotateCcw, Trash2 } from "lucide-react";
import { Link, useNavigate, useParams } from "react-router-dom";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { MarkdownLinkProvider } from "@/components/conversation/MarkdownContent";
import { spaceKeys, spacesApi } from "@/features/spaces/api";
import {
  officeApi,
  officeKeys,
  type OfficeSection,
  type Page,
  type PagePatch,
  type PageSummary,
} from "./api";
import { OfficeBotPanel } from "./OfficeBotPanel";
import {
  SECTION_LABELS,
  ancestors,
  editedAgo,
  isLive,
  officeLinkPageId,
  pageTitle,
  trashedPages,
} from "./officeModel";
import { PageEditor } from "./PageEditor";
import { useOfficeTeam } from "./useOfficeTeam";
import type { TeamMember } from "./PageProperties";
import { PageTree, type OfficeView } from "./PageTree";
import { usePageDrafts } from "./usePageDrafts";

export function OfficeSpacePage() {
  const client = useQueryClient();
  const spacesQuery = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
  });
  const office = spacesQuery.data?.find((space) => space.id === "office");
  const refresh = () =>
    Promise.all([
      client.invalidateQueries({ queryKey: spaceKeys.all }),
      client.invalidateQueries({ queryKey: spaceKeys.catalog }),
      client.invalidateQueries({ queryKey: officeKeys.all }),
    ]);
  const install = useMutation({
    mutationFn: () => spacesApi.install("builtin:office"),
    onSuccess: refresh,
  });
  const enable = useMutation({
    mutationFn: () => spacesApi.toggle("office", true),
    onSuccess: refresh,
  });

  return (
    <section
      className="flex h-full min-h-0 flex-1 flex-col"
      aria-label="Office Space"
    >
      <h1 className="sr-only">Office</h1>
      <AsyncContent
        pending={spacesQuery.isPending}
        error={spacesQuery.error}
        retry={() => spacesQuery.refetch()}
        pendingTitle="Loading Office…"
        errorTitle="Unable to load Spaces"
      >
        {!office?.installed || !office.enabled ? (
          <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 p-6">
            <ErrorNotice error={install.error || enable.error} />
            <EmptyState
              title={
                office?.installed
                  ? "Office is turned off"
                  : "Office is not installed"
              }
              description="Office keeps your pages in a tree, edits them as blocks, and puts Dino beside every page."
            >
              <div className="flex flex-wrap items-center justify-center gap-2">
                {office?.installed ? (
                  <Button
                    onClick={() => enable.mutate()}
                    disabled={enable.isPending}
                  >
                    Enable Office
                  </Button>
                ) : (
                  <Button
                    onClick={() => install.mutate()}
                    disabled={install.isPending}
                  >
                    Install Office
                  </Button>
                )}
                <Button
                  variant="secondary"
                  nativeButton={false}
                  render={<Link to="/spaces" />}
                >
                  Open Spaces
                </Button>
              </div>
            </EmptyState>
          </div>
        ) : (
          <OfficeWorkspace />
        )}
      </AsyncContent>
    </section>
  );
}

function OfficeWorkspace() {
  const { pageId } = useParams<{ pageId?: string }>();
  const navigate = useNavigate();
  const client = useQueryClient();
  const [listView, setView] = useState<"home" | "trash">("home");
  const view: OfficeView = pageId ? "page" : listView;

  const pagesQuery = useQuery({
    queryKey: officeKeys.pages(),
    queryFn: () => officeApi.listPages(),
  });
  const pages = useMemo(() => pagesQuery.data?.items ?? [], [pagesQuery.data]);
  const { team, mainName, nameOf } = useOfficeTeam();

  const activeId = view === "page" ? pageId : undefined;
  const pageQuery = useQuery({
    queryKey: officeKeys.page(activeId ?? ""),
    queryFn: () => officeApi.getPage(activeId ?? ""),
    enabled: Boolean(activeId),
  });
  // Save before another page opens, and when the screen closes.
  const drafts = usePageDrafts(activeId);
  const { edit, flush } = drafts;

  const create = useMutation({
    mutationFn: (input: { section: OfficeSection; parentId?: string }) =>
      officeApi.createPage({ ...input, title: "" }),
    onSuccess: async (created) => {
      client.setQueryData(officeKeys.page(created.id), created);
      await client.invalidateQueries({ queryKey: officeKeys.pages() });
      navigate(`/spaces/office/${created.id}`);
    },
  });

  const trash = useMutation({
    mutationFn: ({ id, trashed }: { id: string; trashed: boolean }) =>
      officeApi.updatePage(id, { trashed }),
    onSuccess: async (saved) => {
      client.setQueryData(officeKeys.page(saved.id), saved);
      await client.invalidateQueries({ queryKey: officeKeys.pages() });
    },
  });

  const remove = useMutation({
    mutationFn: (id: string) => officeApi.deletePage(id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: officeKeys.pages() });
    },
  });

  const page = drafts.withDraft(pageQuery.data);

  const open = (id: string) => {
    flush();
    navigate(`/spaces/office/${encodeURIComponent(id)}`);
  };
  // A page link in Dino's reply opens that page here.
  const openLink = (href: string) => {
    const linked = officeLinkPageId(href);
    if (linked) open(linked);
    return Boolean(linked);
  };

  const error =
    pagesQuery.error ||
    pageQuery.error ||
    drafts.error ||
    create.error ||
    trash.error ||
    remove.error;

  return (
    <div className="flex min-h-0 flex-1">
      <nav
        aria-label="Pages"
        className="flex w-[244px] shrink-0 flex-col border-r border-hair"
      >
        <PageTree
          pages={pages}
          view={view}
          activeId={activeId}
          onOpenHome={() => {
            flush();
            setView("home");
            navigate("/spaces/office");
          }}
          onOpenTrash={() => {
            flush();
            setView("trash");
            navigate("/spaces/office");
          }}
          onSelect={open}
          onCreate={(input) => create.mutate(input)}
          creating={create.isPending}
        />
      </nav>

      <section
        aria-label="Page"
        className="flex min-h-0 min-w-0 flex-1 flex-col"
      >
        <div className="min-h-0 flex-1 overflow-y-auto">
          {view === "home" ? (
            <HomeView
              pages={pages}
              onOpen={open}
              onCreate={() => create.mutate({ section: "team" })}
              error={error}
            />
          ) : view === "trash" ? (
            <TrashView
              pages={pages}
              onRestore={(id) => trash.mutate({ id, trashed: false })}
              onDelete={(id) => remove.mutate(id)}
              busy={trash.isPending || remove.isPending}
              error={error}
            />
          ) : !page ? (
            <div className="p-6">
              <ErrorNotice error={error} />
              {pageQuery.isPending ? (
                <p className="text-sm text-subtle-foreground">Loading page…</p>
              ) : null}
            </div>
          ) : (
            <PageView
              key={page.id}
              page={page}
              pages={pages}
              team={team}
              nameOf={nameOf}
              saving={drafts.saving(page.id)}
              error={error}
              onEdit={(patch) => edit(page.id, patch)}
              onTrash={() => {
                flush();
                trash.mutate({ id: page.id, trashed: true });
              }}
              onRestore={() => trash.mutate({ id: page.id, trashed: false })}
              onOpen={open}
            />
          )}
        </div>
      </section>

      {view === "page" && page && !page.trashed && isLive(pages, page.id) ? (
        <MarkdownLinkProvider value={openLink}>
          <OfficeBotPanel key={page.id} page={page} mainName={mainName} />
        </MarkdownLinkProvider>
      ) : null}
    </div>
  );
}

function PageView({
  page,
  pages,
  team,
  nameOf,
  saving,
  error,
  onEdit,
  onTrash,
  onRestore,
  onOpen,
}: {
  page: Page;
  pages: PageSummary[];
  team: TeamMember[];
  nameOf: (id: string) => string;
  saving: boolean;
  error: unknown;
  onEdit: (patch: PagePatch) => void;
  onTrash: () => void;
  onRestore: () => void;
  onOpen: (id: string) => void;
}) {
  const trail = ancestors(pages, page.id);
  const inTrash = !isLive(pages, page.id);
  return (
    <>
      <div className="sticky top-0 z-[2] flex h-11 items-center gap-1.5 bg-background/90 pr-3 pl-4 text-sm text-subtle-foreground backdrop-blur-sm">
        <nav
          aria-label="Breadcrumb"
          className="flex min-w-0 items-center gap-1.5"
        >
          <span>{SECTION_LABELS[page.section]}</span>
          {trail.map((item) => (
            <span key={item.id} className="flex min-w-0 items-center gap-1.5">
              <span className="opacity-50">/</span>
              <button
                type="button"
                onClick={() => onOpen(item.id)}
                className="truncate hover:text-foreground"
              >
                {pageTitle(item.title)}
              </button>
            </span>
          ))}
          <span className="opacity-50">/</span>
          <b
            className="truncate font-medium text-foreground"
            aria-current="page"
          >
            {pageTitle(page.title)}
          </b>
        </nav>
        <span className="ml-auto flex shrink-0 items-center gap-1">
          <span className="mr-1.5 text-xs" aria-live="polite">
            {saving ? "Saving…" : editedAgo(page.updatedAt)}
          </span>
          {inTrash ? null : (
            <DropdownMenu>
              <DropdownMenuTrigger
                render={
                  <Button size="icon-sm" variant="ghost" aria-label="More" />
                }
              >
                <MoreHorizontal />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem onClick={onTrash}>
                  <Trash2 size={16} strokeWidth={1.5} aria-hidden="true" />
                  Move to Trash
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          )}
        </span>
      </div>
      <div aria-hidden="true" className="h-19 bg-accent" />
      <div className="mx-auto max-w-[760px] px-14 pb-16">
        <div
          aria-hidden="true"
          className="-mt-[26px] grid size-[52px] place-items-center rounded-xl bg-background text-signal shadow-float"
        >
          <FileText className="size-[26px]" />
        </div>
        <ErrorNotice error={error} />
        {inTrash ? (
          <div className="mt-3 flex items-center gap-3 rounded-md bg-attention-surface px-3 py-2 text-sm text-attention">
            This page is in Trash.
            <Button
              size="sm"
              variant="secondary"
              onClick={onRestore}
              className="ml-auto"
            >
              <RotateCcw />
              Restore
            </Button>
          </div>
        ) : null}
        <PageEditor page={page} team={team} nameOf={nameOf} onEdit={onEdit} />
      </div>
    </>
  );
}

function HomeView({
  pages,
  onOpen,
  onCreate,
  error,
}: {
  pages: PageSummary[];
  onOpen: (id: string) => void;
  onCreate: () => void;
  error: unknown;
}) {
  const recent = pages
    .filter((page) => isLive(pages, page.id))
    .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))
    .slice(0, 12);
  return (
    <div className="mx-auto flex max-w-[760px] flex-col gap-4 px-14 py-10">
      <h2 className="text-3xl leading-9.5 font-bold tracking-tight">Home</h2>
      <ErrorNotice error={error} />
      {recent.length ? (
        <>
          <h3 className="text-xs font-medium text-subtle-foreground">
            Recently edited
          </h3>
          <ul className="grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-3">
            {recent.map((page) => (
              <li key={page.id}>
                <button
                  type="button"
                  onClick={() => onOpen(page.id)}
                  className="flex h-24 w-full flex-col justify-between rounded-md bg-item p-3 text-left hover:bg-sidebar-accent"
                >
                  <FileText className="size-4 text-icon" aria-hidden="true" />
                  <span className="truncate text-sm font-medium">
                    {pageTitle(page.title)}
                  </span>
                  <span className="text-xs text-subtle-foreground">
                    {editedAgo(page.updatedAt)}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </>
      ) : (
        <EmptyState
          title="No pages yet"
          description="Start a page for release notes, a roadmap or meeting notes."
        >
          <Button onClick={onCreate}>New page</Button>
        </EmptyState>
      )}
    </div>
  );
}

function TrashView({
  pages,
  onRestore,
  onDelete,
  busy,
  error,
}: {
  pages: PageSummary[];
  onRestore: (id: string) => void;
  onDelete: (id: string) => void;
  busy: boolean;
  error: unknown;
}) {
  const items = trashedPages(pages);
  return (
    <div className="mx-auto flex max-w-[760px] flex-col gap-4 px-14 py-10">
      <h2 className="text-3xl leading-9.5 font-bold tracking-tight">Trash</h2>
      <ErrorNotice error={error} />
      {items.length ? (
        <ul className="flex flex-col">
          {items.map((page) => (
            <li
              key={page.id}
              className="flex items-center gap-2 border-b border-hair py-2 text-sm"
            >
              <FileText className="size-4 text-icon" aria-hidden="true" />
              <span className="min-w-0 flex-1 truncate">
                {pageTitle(page.title)}
              </span>
              <Button
                size="sm"
                variant="ghost"
                disabled={busy}
                onClick={() => onRestore(page.id)}
              >
                <RotateCcw />
                Restore
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={busy}
                aria-label={`Delete ${pageTitle(page.title)} for good`}
                onClick={() => {
                  if (
                    window.confirm(
                      `Delete “${pageTitle(page.title)}” and its pages for good? This cannot be undone.`,
                    )
                  ) {
                    onDelete(page.id);
                  }
                }}
              >
                <Trash2 />
                Delete
              </Button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-sm text-subtle-foreground">Trash is empty.</p>
      )}
    </div>
  );
}
