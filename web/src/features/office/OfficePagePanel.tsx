import { useQuery } from "@tanstack/react-query";
import { ExternalLink, X } from "lucide-react";
import { Link } from "react-router-dom";
import { ErrorNotice } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { ApiError } from "@/lib/http";
import { officeApi, officeKeys } from "./api";
import { editedAgo, isLive } from "./officeModel";
import { PageEditor } from "./PageEditor";
import { useOfficeTeam } from "./useOfficeTeam";
import { usePageDrafts } from "./usePageDrafts";

function whyNot(error: unknown): string | null {
  if (!(error instanceof ApiError)) return null;
  if (error.status === 404) return "This page no longer exists.";
  if (error.status === 409) return "Office is turned off.";
  return null;
}

/** An Office page, edited in one column with the Office screen's rules. */
export function OfficePagePanel({
  pageId,
  onClose,
}: {
  pageId: string;
  onClose: () => void;
}) {
  const pageQuery = useQuery({
    queryKey: officeKeys.page(pageId),
    queryFn: () => officeApi.getPage(pageId),
  });
  const pagesQuery = useQuery({
    queryKey: officeKeys.pages(),
    queryFn: () => officeApi.listPages(),
  });
  const drafts = usePageDrafts(pageId);
  const { team, nameOf } = useOfficeTeam();
  const page = drafts.withDraft(pageQuery.data);
  const inTrash =
    Boolean(page) &&
    Boolean(pagesQuery.data) &&
    !isLive(pagesQuery.data?.items ?? [], pageId);
  const reason = whyNot(pageQuery.error);

  return (
    <aside aria-label="Office page" className="flex h-full min-h-0 flex-col">
      <header className="flex h-11 shrink-0 items-center gap-1 border-b border-hair pr-2 pl-4 text-sm">
        <span className="font-medium">Office page</span>
        <span
          className="ml-auto mr-1 text-xs text-subtle-foreground"
          aria-live="polite"
        >
          {page
            ? drafts.saving(page.id)
              ? "Saving…"
              : editedAgo(page.updatedAt)
            : null}
        </span>
        <Button
          size="icon-sm"
          variant="ghost"
          aria-label="Open in Office"
          nativeButton={false}
          render={
            <Link
              to={`/spaces/office/${encodeURIComponent(pageId)}`}
              onClick={drafts.flush}
            />
          }
        >
          <ExternalLink />
        </Button>
        <Button
          size="icon-sm"
          variant="ghost"
          aria-label="Close"
          onClick={onClose}
        >
          <X />
        </Button>
      </header>
      <ScrollArea className="min-h-0 flex-1">
        <div className="px-4 pb-10">
          {reason ? (
            <p className="mt-4 text-sm text-subtle-foreground">{reason}</p>
          ) : (
            <ErrorNotice error={pageQuery.error || drafts.error} />
          )}
          {pageQuery.isPending ? (
            <p className="mt-4 text-sm text-subtle-foreground">Loading page…</p>
          ) : null}
          {page && inTrash ? (
            <p className="mt-4 text-sm text-subtle-foreground">
              This page is in Trash. Restore it in Office to edit it.
            </p>
          ) : page ? (
            <PageEditor
              key={page.id}
              page={page}
              team={team}
              nameOf={nameOf}
              onEdit={(patch) => drafts.edit(page.id, patch)}
              compact
            />
          ) : null}
        </div>
      </ScrollArea>
    </aside>
  );
}
