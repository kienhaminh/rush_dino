import { useEffect, useMemo, useRef, useState } from "react";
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
import { agentKeys, agentsApi } from "@/features/agents/api";
import { spaceKeys, spacesApi } from "@/features/spaces/api";
import { AutoTextarea } from "./AutoTextarea";
import { BlockList } from "./BlockList";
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
  pageTitle,
  trashedPages,
} from "./officeModel";
import { PageProperties, type TeamMember } from "./PageProperties";
import { PageTree, type OfficeView } from "./PageTree";

const SAVE_DELAY_MS = 900;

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

type Draft = { id: string; patch: PagePatch };
type Drafts = Record<string, PagePatch>;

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
  const agentsQuery = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });
  const agents = useMemo(
    () => agentsQuery.data?.items ?? [],
    [agentsQuery.data],
  );
  const mainName = agents.find((agent) => agent.id === "main")?.name || "Dino";
  // Owner and Reviewer pick from the team, Main first (the roster may not list it).
  const team = useMemo(
    () => [
      { id: "main", name: mainName },
      ...agents
        .filter((agent) => agent.id !== "main")
        .map((agent) => ({ id: agent.id, name: agent.name })),
    ],
    [agents, mainName],
  );

  const activeId = view === "page" ? pageId : undefined;
  const pageQuery = useQuery({
    queryKey: officeKeys.page(activeId ?? ""),
    queryFn: () => officeApi.getPage(activeId ?? ""),
    enabled: Boolean(activeId),
  });

  // What the operator typed wins over a refetch until it is saved. Each page
  // keeps its own draft, so a failed save is not lost when another page opens.
  const [drafts, setDrafts] = useState<Drafts>({});
  const draftsRef = useRef<Drafts>({});
  // One save at a time, so responses cannot land out of order.
  const sendingRef = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const putDrafts = (next: Drafts) => {
    draftsRef.current = next;
    setDrafts(next);
  };

  const save = useMutation({
    mutationFn: ({ id, patch }: Draft) => officeApi.updatePage(id, patch),
    onSuccess: (saved, sent) => {
      client.setQueryData(officeKeys.page(saved.id), saved);
      client.setQueryData(
        officeKeys.pages(),
        (current: { items: PageSummary[] } | undefined) =>
          current
            ? {
                items: current.items.map((item) =>
                  item.id === saved.id
                    ? {
                        id: saved.id,
                        parentId: saved.parentId,
                        section: saved.section,
                        title: saved.title,
                        trashed: saved.trashed,
                        createdAt: saved.createdAt,
                        updatedAt: saved.updatedAt,
                      }
                    : item,
                ),
              }
            : current,
      );
      // Clear the draft only if nothing was typed since this save left.
      if (draftsRef.current[sent.id] === sent.patch) {
        const rest = { ...draftsRef.current };
        delete rest[sent.id];
        putDrafts(rest);
      }
    },
    // A failed save stays as a draft and is sent again on the next edit or
    // page switch; after a good one, whatever else is waiting goes next.
    onSettled: (_saved, failure) => {
      sendingRef.current = false;
      if (!failure && !timer.current) flush();
    },
  });

  function flush() {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    if (sendingRef.current) return;
    const [id, patch] = Object.entries(draftsRef.current)[0] ?? [];
    if (!id || !patch) return;
    sendingRef.current = true;
    save.mutate({ id, patch });
  }

  // Save before another page opens, and when the screen closes.
  useEffect(() => () => flush(), [activeId]); // eslint-disable-line react-hooks/exhaustive-deps

  const edit = (id: string, patch: PagePatch) => {
    const current = draftsRef.current;
    putDrafts({ ...current, [id]: { ...current[id], ...patch } });
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(flush, SAVE_DELAY_MS);
  };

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

  const serverPage = pageQuery.data;
  const page: Page | undefined =
    serverPage && drafts[serverPage.id]
      ? ({ ...serverPage, ...drafts[serverPage.id] } as Page)
      : serverPage;

  const open = (id: string) => {
    flush();
    navigate(`/spaces/office/${id}`);
  };

  const error =
    pagesQuery.error ||
    pageQuery.error ||
    save.error ||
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
              agents={team}
              saving={Boolean(drafts[page.id]) || save.isPending}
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
        <OfficeBotPanel key={page.id} page={page} mainName={mainName} />
      ) : null}
    </div>
  );
}

function PageView({
  page,
  pages,
  agents,
  saving,
  error,
  onEdit,
  onTrash,
  onRestore,
  onOpen,
}: {
  page: Page;
  pages: PageSummary[];
  agents: TeamMember[];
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
        <AutoTextarea
          aria-label="Page title"
          maxLength={200}
          value={page.title}
          placeholder="Untitled"
          onChange={(event) =>
            onEdit({ title: event.target.value.replace(/\n/g, " ") })
          }
          className="mt-3.5 mb-1.5 text-3xl leading-9.5 font-bold tracking-tight text-foreground"
        />
        <PageProperties
          properties={page.properties}
          agents={agents}
          onChange={(properties) => onEdit({ properties })}
        />
        <div className="mt-1.5 mb-3.5 h-px bg-hair" />
        <BlockList
          blocks={page.blocks}
          onChange={(blocks) => onEdit({ blocks })}
        />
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
