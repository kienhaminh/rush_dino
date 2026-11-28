import { useEffect, useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { officeApi, officeKeys, type Page, type PagePatch } from "./api";
import type { PageSummary } from "./api";

const SAVE_DELAY_MS = 900;

type Draft = { id: string; patch: PagePatch };
type Drafts = Record<string, PagePatch>;

function summaryOf(page: Page): PageSummary {
  return {
    id: page.id,
    parentId: page.parentId,
    section: page.section,
    title: page.title,
    trashed: page.trashed,
    createdBy: page.createdBy,
    createdAt: page.createdAt,
    updatedAt: page.updatedAt,
  };
}

/**
 * Autosave for Office pages (docs/features/office.md, Saving): an edit saves
 * about a second after typing stops and on `flush`; what was typed wins over a
 * refetch until it is saved; each page keeps its own draft, so a failed save
 * is not lost when another page opens; and saves go one at a time, so
 * responses cannot land out of order. Unsaved edits are sent when the screen
 * closes, and when `openId` changes.
 */
export function usePageDrafts(openId?: string) {
  const client = useQueryClient();
  const [drafts, setDrafts] = useState<Drafts>({});
  const draftsRef = useRef<Drafts>({});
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
                  item.id === saved.id ? summaryOf(saved) : item,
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
    // flush; after a good one, whatever else is waiting goes next.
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

  useEffect(() => () => flush(), [openId]); // eslint-disable-line react-hooks/exhaustive-deps

  const edit = (id: string, patch: PagePatch) => {
    const current = draftsRef.current;
    putDrafts({ ...current, [id]: { ...current[id], ...patch } });
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(flush, SAVE_DELAY_MS);
  };

  /** The page as the operator sees it: the server's copy with any draft on top. */
  const withDraft = (page: Page | undefined): Page | undefined =>
    page && drafts[page.id] ? ({ ...page, ...drafts[page.id] } as Page) : page;

  return {
    edit,
    flush,
    withDraft,
    saving: (id: string) => Boolean(drafts[id]) || save.isPending,
    error: save.error,
  };
}
