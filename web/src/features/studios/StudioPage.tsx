import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "react-router-dom";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { QuietIcon } from "@/components/QuietIcon";
import { Modal } from "@/components/Modal";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import {
  requestedDomains,
  studioFrameSource,
  studioKeys,
  studiosApi,
} from "./api";
import type { StudioDetail, StudioRevision } from "./api";

/** `agent:main` reads as "Agent main"; operators keep their own name. */
function authorLabel(author: string): string {
  return author.replace(/^agent:/, "Agent ");
}

const statusLabel: Record<StudioRevision["status"], string> = {
  ready: "Ready",
  awaiting_approval: "Awaiting approval",
  rejected: "Rejected",
};

function ApprovalBanner({
  studio,
  revision,
}: {
  studio: StudioDetail;
  revision: StudioRevision;
}) {
  const client = useQueryClient();
  const decide = useMutation({
    mutationFn: (decision: "approve" | "reject") =>
      studiosApi.decide(studio.id, revision.revision, decision),
    onSuccess: () => client.invalidateQueries({ queryKey: studioKeys.all }),
  });
  const domains = requestedDomains(revision, studio.approvedPermissions);
  return (
    <Alert className="studio-approval">
      <QuietIcon name="settings" />
      <AlertTitle>Revision {revision.revision} needs your approval</AlertTitle>
      <AlertDescription>
        <p>{authorLabel(revision.author)} asks this studio to reach:</p>
        <ScrollArea
          className="studio-domains-scroll"
          viewportProps={{ "aria-label": "Requested domains" }}
        >
          <ul className="studio-domains">
            {domains.map((domain) => (
              <li key={domain}>
                <code>https://{domain}</code>
              </li>
            ))}
          </ul>
        </ScrollArea>
        <p>
          The studio keeps running revision {studio.activeRevision ?? "none"}{" "}
          until you decide.
        </p>
        <ErrorNotice error={decide.error} />
        <div className="flex flex-wrap gap-2">
          <Button
            disabled={decide.isPending}
            onClick={() => decide.mutate("approve")}
            type="button"
          >
            Approve
          </Button>
          <Button
            disabled={decide.isPending}
            onClick={() => decide.mutate("reject")}
            type="button"
            variant="outline"
          >
            Reject
          </Button>
        </div>
      </AlertDescription>
    </Alert>
  );
}

function RevisionList({
  studio,
  reviewing,
  onReview,
}: {
  studio: StudioDetail;
  reviewing: number | undefined;
  onReview: (revision: number) => void;
}) {
  const client = useQueryClient();
  const activate = useMutation({
    mutationFn: (revision: number) => studiosApi.activate(studio.id, revision),
    onSuccess: () => client.invalidateQueries({ queryKey: studioKeys.all }),
  });
  return (
    <ScrollArea
      className="studio-revisions"
      viewportProps={{ "aria-label": "Revisions" }}
    >
      <h2>Revisions</h2>
      <ErrorNotice error={activate.error} />
      <ol>
        {studio.revisions.map((revision) => (
          <li key={revision.revision}>
            <div className="flex items-center justify-between gap-2">
              <strong>Revision {revision.revision}</strong>
              {revision.active ? (
                <Badge>Active</Badge>
              ) : (
                <Badge variant="outline">{statusLabel[revision.status]}</Badge>
              )}
            </div>
            <p className="text-xs text-muted-foreground">
              {authorLabel(revision.author)} · {revision.fileCount} files ·{" "}
              {new Date(revision.createdAt).toLocaleString()}
            </p>
            {revision.permissions.network.length ? (
              <p className="text-xs text-muted-foreground">
                Network: {revision.permissions.network.join(", ")}
              </p>
            ) : null}
            {revision.status === "ready" && !revision.active ? (
              <Button
                disabled={activate.isPending}
                onClick={() => activate.mutate(revision.revision)}
                size="sm"
                type="button"
                variant="outline"
              >
                Use this revision
              </Button>
            ) : null}
            {revision.status === "awaiting_approval" &&
            revision.revision !== reviewing ? (
              <Button
                onClick={() => onReview(revision.revision)}
                size="sm"
                type="button"
                variant="outline"
              >
                Review
              </Button>
            ) : null}
          </li>
        ))}
      </ol>
    </ScrollArea>
  );
}

function DeleteStudio({
  studio,
  onClose,
}: {
  studio: StudioDetail;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const remove = useMutation({
    mutationFn: () => studiosApi.remove(studio.id),
    onSuccess: async () => {
      client.removeQueries({ queryKey: studioKeys.detail(studio.id) });
      await client.invalidateQueries({ queryKey: studioKeys.all });
      navigate("/studios");
    },
  });
  return (
    <Modal
      title={`Delete ${studio.name}?`}
      busy={remove.isPending}
      onClose={onClose}
      footer={
        <div className="flex flex-wrap justify-end gap-2">
          <Button
            disabled={remove.isPending}
            onClick={onClose}
            type="button"
            variant="outline"
          >
            Cancel
          </Button>
          <Button
            disabled={remove.isPending}
            onClick={() => remove.mutate()}
            type="button"
            variant="destructive"
          >
            Delete studio
          </Button>
        </div>
      }
    >
      <p>This removes every revision of this studio and its files.</p>
      <ErrorNotice error={remove.error} />
    </Modal>
  );
}

function StudioView({ studio }: { studio: StudioDetail }) {
  const [deleting, setDeleting] = useState(false);
  const [chosen, setChosen] = useState<number>();
  const awaiting = studio.revisions.filter(
    (revision) => revision.status === "awaiting_approval",
  );
  // The newest revision awaiting approval, unless the operator picked another.
  const pending =
    awaiting.find((revision) => revision.revision === chosen) ?? awaiting[0];
  const active = studio.activeRevision;
  return (
    <div className="studio-page">
      <header className="studio-bar">
        <Button
          aria-label="All studios"
          nativeButton={false}
          render={<Link to="/studios" />}
          size="icon-sm"
          title="All studios"
          variant="ghost"
        >
          <QuietIcon name="back" />
        </Button>
        <div className="min-w-0 flex-1">
          <h1 className="truncate">{studio.name}</h1>
          <p className="truncate text-xs text-muted-foreground">
            {active ? `Revision ${active}` : "No ready revision"}
            {studio.description ? ` · ${studio.description}` : ""}
          </p>
        </div>
        <Button
          onClick={() => setDeleting(true)}
          size="sm"
          type="button"
          variant="ghost"
        >
          Delete
        </Button>
      </header>
      {pending ? (
        <ApprovalBanner
          key={pending.revision}
          revision={pending}
          studio={studio}
        />
      ) : null}
      <div className="studio-body">
        {active && studio.entry && studio.frameKey ? (
          <iframe
            className="studio-frame"
            key={active}
            sandbox="allow-scripts"
            src={studioFrameSource(
              studio.id,
              active,
              studio.frameKey,
              studio.entry,
            )}
            title={studio.name}
          />
        ) : (
          <div className="studio-frame studio-frame-empty">
            <p>This studio has no revision you can open yet.</p>
          </div>
        )}
        <RevisionList
          onReview={setChosen}
          reviewing={pending?.revision}
          studio={studio}
        />
      </div>
      {deleting ? (
        <DeleteStudio onClose={() => setDeleting(false)} studio={studio} />
      ) : null}
    </div>
  );
}

export function StudioPage() {
  const { id = "" } = useParams<{ id: string }>();
  const query = useQuery({
    queryKey: studioKeys.detail(id),
    queryFn: ({ signal }) => studiosApi.detail(id, signal),
    refetchInterval: 4000,
  });
  return (
    <AsyncContent
      pending={query.isPending}
      error={query.error}
      retry={query.refetch}
    >
      {query.data ? <StudioView studio={query.data} /> : null}
    </AsyncContent>
  );
}
