import { cn } from "@/lib/utils";
import { AutoTextarea } from "./AutoTextarea";
import { BlockList } from "./BlockList";
import type { Page, PagePatch } from "./api";
import { PageProperties, type TeamMember } from "./PageProperties";

/** A page's title, writer, properties and blocks, as edited on the Office screen and in the page panel. */
export function PageEditor({
  page,
  team,
  nameOf,
  onEdit,
  compact = false,
}: {
  page: Page;
  team: TeamMember[];
  nameOf: (id: string) => string;
  onEdit: (patch: PagePatch) => void;
  compact?: boolean;
}) {
  return (
    <>
      <AutoTextarea
        aria-label="Page title"
        maxLength={200}
        value={page.title}
        placeholder="Untitled"
        onChange={(event) =>
          onEdit({ title: event.target.value.replace(/\n/g, " ") })
        }
        className={cn(
          "mt-3.5 mb-1.5 font-bold tracking-tight text-foreground",
          compact ? "text-xl leading-7" : "text-3xl leading-9.5",
        )}
      />
      {page.createdBy ? (
        <p className="mb-1.5 text-xs text-subtle-foreground">
          Written by {nameOf(page.createdBy)}
        </p>
      ) : null}
      <PageProperties
        properties={page.properties}
        agents={team}
        onChange={(properties) => onEdit({ properties })}
      />
      <div className="mt-1.5 mb-3.5 h-px bg-hair" />
      <BlockList
        blocks={page.blocks}
        onChange={(blocks) => onEdit({ blocks })}
      />
    </>
  );
}
