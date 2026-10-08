import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle, FileText, RotateCcw } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@/components/ui/empty";
import { Field, FieldDescription, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { messageOf } from "../../lib/http";
import { MarkdownContent } from "../chat/MarkdownContent";
import {
  specKeys,
  specsApi,
  type SpecDecision,
  type SpecDetail,
  type SpecRevision,
  type SpecSummary,
} from "./specs-api";

type ProjectSpecsProps = {
  projectId: string;
  compact?: boolean;
  onOpenLibrary?: (slug?: string) => void;
  onCloseSpec?: (slug: string) => void;
  initialSlug?: string;
};

type SpecFilter = "all" | "pending" | "retired";
const EMPTY_SPECS: SpecSummary[] = [];

export function ProjectSpecs(props: ProjectSpecsProps) {
  return <ProjectSpecsPanel key={props.projectId} {...props} />;
}

function ProjectSpecsPanel({
  projectId,
  compact = false,
  onOpenLibrary,
  onCloseSpec,
  initialSlug,
}: ProjectSpecsProps) {
  const client = useQueryClient();
  const [filter, setFilter] = useState<SpecFilter>("all");
  const [search, setSearch] = useState("");
  const [selection, setSelection] = useState<{
    initialSlug: string | undefined;
    compact: boolean;
    slug: string | null;
  }>(() => ({
    initialSlug,
    compact,
    slug: compact ? null : (initialSlug ?? null),
  }));
  const selectedSlug =
    selection.initialSlug === initialSlug && selection.compact === compact
      ? selection.slug
      : compact
        ? null
        : (initialSlug ?? null);

  const specsQuery = useQuery({
    queryKey: specKeys.list(projectId),
    queryFn: ({ signal }) => specsApi.list(projectId, signal),
    enabled: !!projectId,
    staleTime: 5_000,
    refetchInterval: 15_000,
  });
  const specs = specsQuery.data?.items ?? EMPTY_SPECS;
  const visibleSpecs = useMemo(() => {
    const needle = search.trim().toLocaleLowerCase();
    return specs
      .filter((spec) => {
        const matchesFilter =
          filter === "all" ||
          (filter === "pending" && spec.openState === "submitted") ||
          (filter === "retired" && spec.retiredAt !== null);
        const matchesSearch =
          !needle ||
          spec.title.toLocaleLowerCase().includes(needle) ||
          spec.slug.toLocaleLowerCase().includes(needle);
        return matchesFilter && matchesSearch;
      })
      .sort(
        (a, b) => rankSpec(a) - rankSpec(b) || a.title.localeCompare(b.title),
      );
  }, [filter, search, specs]);

  const openSpec = (slug: string) => {
    if (compact && onOpenLibrary) {
      onOpenLibrary(slug);
      return;
    }
    setSelection({ initialSlug, compact, slug });
  };

  const listError = specsQuery.error;
  const failedWithoutData = specsQuery.isError && !specsQuery.data;

  return (
    <Card className="min-w-0">
      <CardHeader className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div className="grid gap-1">
          <CardTitle className="flex flex-wrap items-center gap-2">
            Specs
            <Badge variant="secondary">{specs.length}</Badge>
            {specsQuery.isFetching && specsQuery.data ? (
              <span className="text-xs font-normal text-muted-foreground">
                Refreshing…
              </span>
            ) : null}
          </CardTitle>
          <CardDescription>
            Living behavior documents managed through agent-authored revisions.
          </CardDescription>
        </div>
        {compact && onOpenLibrary ? (
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => onOpenLibrary()}
          >
            Open in Library
          </Button>
        ) : null}
      </CardHeader>

      <CardContent className="flex min-w-0 flex-col gap-4">
        {specsQuery.isPending ? (
          <SpecsLoading compact={compact} />
        ) : failedWithoutData ? (
          <Alert variant="destructive">
            <AlertCircle />
            <AlertTitle>Specs could not be loaded</AlertTitle>
            <AlertDescription className="flex flex-wrap items-center justify-between gap-3">
              <span>{messageOf(listError)}</span>
              <Button
                type="button"
                size="sm"
                variant="outline"
                onClick={() => void specsQuery.refetch()}
              >
                Try again
              </Button>
            </AlertDescription>
          </Alert>
        ) : (
          <>
            {specsQuery.isError ? (
              <Alert variant="destructive">
                <AlertCircle />
                <AlertTitle>Showing saved Specs</AlertTitle>
                <AlertDescription className="flex flex-wrap items-center justify-between gap-3">
                  <span>Refresh failed: {messageOf(listError)}</span>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={() => void specsQuery.refetch()}
                  >
                    Try again
                  </Button>
                </AlertDescription>
              </Alert>
            ) : null}

            {specs.length === 0 ? (
              <Empty className="min-h-44 rounded-lg border border-dashed p-5">
                <EmptyHeader>
                  <EmptyMedia variant="icon">
                    <FileText />
                  </EmptyMedia>
                  <EmptyTitle>No Specs yet</EmptyTitle>
                  <EmptyDescription>
                    Main and the team draft a Spec when a request changes an
                    area or when you ask them to define its behavior.
                  </EmptyDescription>
                </EmptyHeader>
                {compact && onOpenLibrary ? (
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => onOpenLibrary()}
                  >
                    Open in Library
                  </Button>
                ) : null}
              </Empty>
            ) : (
              <>
                {!compact ? (
                  <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
                    <Tabs
                      value={filter}
                      onValueChange={(value) => setFilter(value as SpecFilter)}
                    >
                      <TabsList aria-label="Filter Specs">
                        <TabsTrigger value="all">All</TabsTrigger>
                        <TabsTrigger value="pending">
                          Awaiting approval
                        </TabsTrigger>
                        <TabsTrigger value="retired">Retired</TabsTrigger>
                      </TabsList>
                    </Tabs>
                    <Input
                      value={search}
                      onChange={(event) => setSearch(event.target.value)}
                      className="sm:max-w-xs"
                      placeholder="Search Specs"
                      aria-label="Search Specs"
                    />
                  </div>
                ) : null}

                {visibleSpecs.length ? (
                  <div className="divide-y rounded-lg border">
                    {(compact ? visibleSpecs.slice(0, 5) : visibleSpecs).map(
                      (spec) => (
                        <SpecRow
                          key={spec.slug}
                          spec={spec}
                          onOpen={() => openSpec(spec.slug)}
                        />
                      ),
                    )}
                  </div>
                ) : (
                  <Empty className="min-h-36 rounded-lg border border-dashed p-5">
                    <EmptyHeader>
                      <EmptyTitle>No Specs match</EmptyTitle>
                      <EmptyDescription>
                        Try another filter or search term.
                      </EmptyDescription>
                    </EmptyHeader>
                  </Empty>
                )}
                {compact && visibleSpecs.length > 5 ? (
                  <p className="text-center text-sm text-muted-foreground">
                    And {visibleSpecs.length - 5} more Specs in the Library.
                  </p>
                ) : null}
              </>
            )}
          </>
        )}
      </CardContent>

      {!compact && selectedSlug ? (
        <SpecReviewDialog
          key={`${projectId}/${selectedSlug}`}
          projectId={projectId}
          slug={selectedSlug}
          close={() => {
            setSelection({ initialSlug, compact, slug: null });
            onCloseSpec?.(selectedSlug);
          }}
          refreshList={() =>
            client.invalidateQueries({
              queryKey: specKeys.list(projectId),
              exact: true,
            })
          }
        />
      ) : null}
    </Card>
  );
}

function SpecsLoading({ compact }: { compact: boolean }) {
  return (
    <div
      className="flex flex-col gap-3"
      role="status"
      aria-label="Loading Specs"
    >
      {Array.from({ length: compact ? 3 : 5 }, (_, index) => (
        <div className="flex items-center gap-3 py-2" key={index}>
          <Skeleton className="size-8 rounded-md" />
          <div className="flex min-w-0 flex-1 flex-col gap-2">
            <Skeleton className="h-4 w-2/5" />
            <Skeleton className="h-3 w-1/4" />
          </div>
          <Skeleton className="h-5 w-20" />
        </div>
      ))}
    </div>
  );
}

function rankSpec(spec: SpecSummary) {
  if (spec.openState === "submitted") return 0;
  if (spec.openState === "draft") return 1;
  if (spec.retiredAt) return 3;
  return 2;
}

function preferredRevision(revisions: SpecRevision[]) {
  return (
    revisions.find((revision) => revision.state === "submitted") ??
    revisions.find((revision) => revision.state === "draft") ??
    revisions.find((revision) => revision.state === "approved") ??
    revisions[0]
  );
}

function SpecRow({ spec, onOpen }: { spec: SpecSummary; onOpen: () => void }) {
  return (
    <Button
      type="button"
      variant="ghost"
      className="h-auto w-full justify-start rounded-none px-3 py-3 text-left first:rounded-t-lg last:rounded-b-lg hover:bg-muted/50"
      onClick={onOpen}
      aria-label={`Open Spec ${spec.title}`}
    >
      <FileText className="shrink-0 text-muted-foreground" />
      <span className="flex min-w-0 flex-1 flex-col gap-1">
        <span className="flex min-w-0 flex-wrap items-center gap-2">
          <span
            className={`truncate font-medium ${spec.retiredAt ? "text-muted-foreground" : "text-foreground"}`}
          >
            {spec.title}
          </span>
          {spec.openState === "submitted" ? (
            <Badge variant="outline">Awaiting approval</Badge>
          ) : spec.openState === "draft" ? (
            <Badge variant="secondary">Draft</Badge>
          ) : null}
          {spec.retiredAt ? <Badge variant="secondary">Retired</Badge> : null}
          {spec.drift > 0 ? (
            <Badge variant="destructive">Drift ×{spec.drift}</Badge>
          ) : null}
        </span>
        <span className="truncate font-mono text-xs text-muted-foreground">
          {spec.slug}
        </span>
      </span>
      <span className="shrink-0 text-right text-xs text-muted-foreground">
        {spec.current === null
          ? "No approved revision"
          : spec.retiredAt
            ? `Last approved r${spec.current}`
            : `Approved r${spec.current}`}
      </span>
    </Button>
  );
}

function SpecReviewDialog({
  projectId,
  slug,
  close,
  refreshList,
}: {
  projectId: string;
  slug: string;
  close: () => void;
  refreshList: () => Promise<unknown>;
}) {
  const client = useQueryClient();
  const [note, setNote] = useState("");
  const [revisionId, setRevisionId] = useState<string | null>(null);
  const detailQuery = useQuery({
    queryKey: specKeys.detail(projectId, slug),
    queryFn: ({ signal }) => specsApi.get(projectId, slug, signal),
    staleTime: 5_000,
    refetchInterval: 15_000,
  });

  const refreshAfterMutation = async () => {
    await Promise.all([
      client.invalidateQueries({
        queryKey: specKeys.detail(projectId, slug),
        exact: true,
      }),
      refreshList(),
    ]);
  };
  const decision = useMutation({
    mutationFn: ({
      revision,
      choice,
      decisionNote,
    }: {
      revision: SpecRevision;
      choice: SpecDecision;
      decisionNote?: string;
    }) => specsApi.decide(projectId, slug, revision.id, choice, decisionNote),
    onSuccess: async () => {
      setNote("");
      await refreshAfterMutation();
    },
    onError: refreshAfterMutation,
  });
  const lifecycle = useMutation({
    mutationFn: (action: "retire" | "reinstate") =>
      action === "retire"
        ? specsApi.retire(projectId, slug)
        : specsApi.reinstate(projectId, slug),
    onSuccess: refreshAfterMutation,
    onError: refreshAfterMutation,
  });
  const detail = detailQuery.data;
  const submitted = detail?.revisions.find(
    (revision) => revision.state === "submitted",
  );
  const selectedRevision = detail
    ? (detail.revisions.find((revision) => revision.id === revisionId) ??
      preferredRevision(detail.revisions))
    : undefined;
  const canDecide = selectedRevision?.id === submitted?.id;
  const error = decision.error ?? lifecycle.error;

  return (
    <Dialog
      open
      onOpenChange={(open) => !open && !busy(decision, lifecycle) && close()}
    >
      <DialogContent className="flex max-h-[92dvh] flex-col gap-0 overflow-hidden p-0 sm:max-w-4xl">
        <DialogHeader className="shrink-0 border-b px-4 py-4 pr-12 sm:px-6">
          <DialogTitle>{detail?.title ?? slug}</DialogTitle>
          <DialogDescription>
            Read drafts, proposals and approved revisions for this Spec.
          </DialogDescription>
        </DialogHeader>

        <div className="min-h-0 flex-1 overflow-y-auto p-4 sm:p-6">
          <div className="flex flex-col gap-4">
            {detailQuery.isPending ? (
              <div
                className="flex flex-col gap-4"
                role="status"
                aria-label="Loading Spec"
              >
                <Skeleton className="h-6 w-48" />
                <Skeleton className="h-5 w-72" />
                <Skeleton className="h-56 w-full" />
              </div>
            ) : detailQuery.isError && !detail ? (
              <Alert variant="destructive">
                <AlertCircle />
                <AlertTitle>Spec could not be loaded</AlertTitle>
                <AlertDescription className="flex flex-wrap items-center justify-between gap-3">
                  <span>{messageOf(detailQuery.error)}</span>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={() => void detailQuery.refetch()}
                  >
                    Try again
                  </Button>
                </AlertDescription>
              </Alert>
            ) : detail ? (
              <>
                {detailQuery.isError ? (
                  <Alert variant="destructive">
                    <AlertCircle />
                    <AlertDescription>
                      Showing saved revision data. Refresh failed:{" "}
                      {messageOf(detailQuery.error)}
                    </AlertDescription>
                  </Alert>
                ) : null}
                {detail.restored ? (
                  <Alert>
                    <RotateCcw />
                    <AlertDescription>
                      The approved Spec file differed from its saved revision
                      and was restored from the database.
                    </AlertDescription>
                  </Alert>
                ) : null}
                <SpecDetailContent
                  detail={detail}
                  revisionId={selectedRevision?.id ?? ""}
                  onRevisionChange={setRevisionId}
                />
                {error ? <MutationError error={error} /> : null}
                {submitted && canDecide ? (
                  <DecisionPanel
                    submitted={submitted}
                    note={note}
                    setNote={setNote}
                    pending={decision.isPending || lifecycle.isPending}
                    onDecide={(choice) =>
                      decision.mutate({
                        revision: submitted,
                        choice,
                        decisionNote: note.trim() || undefined,
                      })
                    }
                  />
                ) : submitted ? (
                  <section className="flex flex-col gap-3 rounded-lg border p-4 sm:flex-row sm:items-center sm:justify-between">
                    <p className="text-sm text-muted-foreground">
                      A revision is awaiting approval. Select it in the history
                      above to compare it with the current approved Spec and
                      make an operator decision.
                    </p>
                    <Button
                      type="button"
                      variant="outline"
                      onClick={() => setRevisionId(submitted.id)}
                    >
                      Review submitted revision
                    </Button>
                  </section>
                ) : detail.retiredAt ? (
                  <LifecyclePanel
                    detail={detail}
                    action="reinstate"
                    pending={lifecycle.isPending || decision.isPending}
                    onAction={() => lifecycle.mutate("reinstate")}
                  />
                ) : (
                  <LifecyclePanel
                    detail={detail}
                    action="retire"
                    pending={lifecycle.isPending || decision.isPending}
                    onAction={() => lifecycle.mutate("retire")}
                  />
                )}
              </>
            ) : null}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function busy(
  decision: { isPending: boolean },
  lifecycle: { isPending: boolean },
) {
  return decision.isPending || lifecycle.isPending;
}

function SpecDetailContent({
  detail,
  revisionId,
  onRevisionChange,
}: {
  detail: SpecDetail;
  revisionId: string;
  onRevisionChange: (revisionId: string) => void;
}) {
  const defaultRevision = preferredRevision(detail.revisions);
  const activeRevision =
    detail.revisions.find((revision) => revision.id === revisionId) ??
    defaultRevision;
  const approved = detail.revisions.find(
    (revision) => revision.state === "approved",
  );

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div className="flex flex-col gap-2">
          <div className="flex flex-wrap items-center gap-2">
            {detail.retiredAt ? (
              <Badge variant="secondary">Retired</Badge>
            ) : null}
            {detail.revisions.some(
              (revision) => revision.state === "submitted",
            ) ? (
              <Badge variant="outline">Awaiting approval</Badge>
            ) : null}
            {detail.revisions.some((revision) => revision.state === "draft") ? (
              <Badge variant="secondary">Draft</Badge>
            ) : null}
            {approved ? (
              <Badge variant="secondary">
                {detail.retiredAt ? "Last approved" : "Current"} r
                {approved.number}
              </Badge>
            ) : null}
            {detail.drift.length ? (
              <Badge variant="destructive">
                Drift ×
                {detail.drift.reduce(
                  (count, issue) => count + issue.occurrences,
                  0,
                )}
              </Badge>
            ) : null}
          </div>
          <p className="break-all font-mono text-xs text-muted-foreground">
            {detail.path}
          </p>
        </div>
        <p className="text-xs text-muted-foreground">
          {detail.revisions.length}{" "}
          {detail.revisions.length === 1 ? "revision" : "revisions"}
        </p>
      </div>

      {detail.drift.length ? (
        <Alert variant="destructive">
          <AlertCircle />
          <AlertTitle>Spec drift</AlertTitle>
          <AlertDescription className="flex flex-col gap-2">
            {detail.drift.map((issue) => (
              <div
                className="flex flex-wrap items-center gap-2"
                key={issue.criterion}
              >
                <Badge variant="destructive">
                  {issue.criterion} ×{issue.occurrences}
                </Badge>
                <span>Last seen {formatTime(issue.lastSeenAt)}</span>
                {typeof issue.lastEvidence === "string" ? (
                  <span>{issue.lastEvidence}</span>
                ) : null}
              </div>
            ))}
          </AlertDescription>
        </Alert>
      ) : null}

      {detail.revisions.length ? (
        <Tabs
          value={activeRevision?.id ?? ""}
          onValueChange={(value) => onRevisionChange(String(value))}
          className="min-w-0"
        >
          <div className="overflow-x-auto pb-1">
            <TabsList aria-label="Spec revision history" className="w-max">
              {detail.revisions.map((revision) => (
                <TabsTrigger
                  key={revision.id}
                  value={revision.id}
                  aria-label={`Show ${revisionLabel(revision)} revision`}
                >
                  {revisionLabel(revision)}
                </TabsTrigger>
              ))}
            </TabsList>
          </div>
          {detail.revisions.map((revision) => (
            <TabsContent value={revision.id} key={revision.id} className="mt-4">
              <RevisionContent revision={revision} approved={approved} />
            </TabsContent>
          ))}
        </Tabs>
      ) : (
        <Empty className="rounded-lg border border-dashed p-5">
          <EmptyHeader>
            <EmptyTitle>No revision history</EmptyTitle>
            <EmptyDescription>
              This Spec does not have any saved revisions yet.
            </EmptyDescription>
          </EmptyHeader>
        </Empty>
      )}
    </div>
  );
}

function RevisionContent({
  revision,
  approved,
}: {
  revision: SpecRevision;
  approved: SpecRevision | undefined;
}) {
  const isSubmitted = revision.state === "submitted";
  const hasProposal =
    isSubmitted && approved !== undefined && approved.id !== revision.id;
  const diff =
    hasProposal && approved
      ? lineDiff(approved.content, revision.content)
      : null;

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Badge
          variant={revision.state === "rejected" ? "destructive" : "secondary"}
        >
          {revisionStateLabel(revision)}
        </Badge>
        {revision.baseNumber !== null ? (
          <span className="text-xs text-muted-foreground">
            Based on r{revision.baseNumber}
          </span>
        ) : revision.state === "submitted" ? (
          <span className="text-xs text-muted-foreground">First revision</span>
        ) : null}
        <span className="text-xs text-muted-foreground">
          Created {formatTime(revision.createdAt)} by {revision.author}
        </span>
      </div>

      {revision.submittedAt ? (
        <p className="text-xs text-muted-foreground">
          Submitted {formatTime(revision.submittedAt)}
        </p>
      ) : null}
      {revision.decidedAt ? (
        <p className="text-xs text-muted-foreground">
          Decided {formatTime(revision.decidedAt)}
          {revision.decidedBy ? ` by ${revision.decidedBy}` : ""}
        </p>
      ) : null}
      {revision.note ? (
        <Alert>
          <AlertDescription>
            {revision.state === "draft" || revision.state === "submitted"
              ? "Last note: "
              : "Decision note: "}
            {revision.note}
          </AlertDescription>
        </Alert>
      ) : null}

      {hasProposal && diff ? (
        <Tabs defaultValue="changes">
          <TabsList aria-label="Revision content view">
            <TabsTrigger value="changes">
              Changes from r{approved?.number}
            </TabsTrigger>
            <TabsTrigger value="rendered">Rendered content</TabsTrigger>
          </TabsList>
          <TabsContent value="changes" className="mt-3">
            {diff.length ? (
              <div className="max-h-[45dvh] overflow-auto rounded-lg border bg-muted/30 p-3">
                <pre className="whitespace-pre-wrap break-words font-mono text-xs leading-relaxed">
                  {diff.map((line, index) => (
                    <span
                      className={
                        line.kind === "added"
                          ? "block bg-primary/10 text-primary"
                          : line.kind === "removed"
                            ? "block bg-destructive/10 text-destructive"
                            : "block text-muted-foreground"
                      }
                      key={`${index}/${line.kind}`}
                    >
                      {line.kind === "added"
                        ? "+ "
                        : line.kind === "removed"
                          ? "− "
                          : "  "}
                      {line.text || " "}
                    </span>
                  ))}
                </pre>
              </div>
            ) : (
              <p className="text-sm text-muted-foreground">
                The proposal has no content differences from its approved
                baseline.
              </p>
            )}
          </TabsContent>
          <TabsContent value="rendered" className="mt-3">
            <MarkdownPanel content={revision.content} />
          </TabsContent>
        </Tabs>
      ) : hasProposal ? (
        <div className="flex flex-col gap-3">
          <Alert>
            <AlertDescription>
              This proposal is too large for an inline diff. The rendered
              proposal and its approved baseline are both available below.
            </AlertDescription>
          </Alert>
          <h4 className="font-medium">Proposed content</h4>
          <MarkdownPanel content={revision.content} />
          <details className="rounded-lg border p-3">
            <summary className="cursor-pointer font-medium">
              Approved baseline r{approved?.number}
            </summary>
            <div className="mt-3">
              <MarkdownPanel content={approved?.content ?? ""} />
            </div>
          </details>
        </div>
      ) : (
        <MarkdownPanel content={revision.content} />
      )}
    </div>
  );
}

function MarkdownPanel({ content }: { content: string }) {
  return (
    <div className="max-h-[45dvh] overflow-y-auto rounded-lg border bg-card p-4">
      <MarkdownContent content={content} />
    </div>
  );
}

function DecisionPanel({
  submitted,
  note,
  setNote,
  pending,
  onDecide,
}: {
  submitted: SpecRevision;
  note: string;
  setNote: (value: string) => void;
  pending: boolean;
  onDecide: (decision: SpecDecision) => void;
}) {
  const needsNote = !note.trim();
  return (
    <section
      className="flex flex-col gap-3 rounded-lg border p-4"
      aria-label="Operator decision"
    >
      <div>
        <h3 className="font-medium">Operator decision</h3>
        <p className="text-sm text-muted-foreground">
          Approving makes this an immutable revision. Requesting changes returns
          it to a draft for the team to update.
        </p>
      </div>
      <Field>
        <FieldLabel htmlFor={`spec-note-${submitted.id}`}>
          Decision note
        </FieldLabel>
        <Textarea
          id={`spec-note-${submitted.id}`}
          value={note}
          onChange={(event) => setNote(event.target.value)}
          placeholder="Required to request changes or reject"
          rows={3}
          disabled={pending}
        />
        <FieldDescription>
          A note is required when requesting changes or rejecting this revision.
        </FieldDescription>
      </Field>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Button
          type="button"
          variant="destructive"
          disabled={pending || needsNote}
          onClick={() => onDecide("reject")}
        >
          Reject
        </Button>
        <div className="flex flex-wrap gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={pending || needsNote}
            onClick={() => onDecide("request_changes")}
          >
            Request Changes
          </Button>
          <Button
            type="button"
            disabled={pending}
            onClick={() => onDecide("approve")}
          >
            {pending ? "Saving decision…" : "Approve"}
          </Button>
        </div>
      </div>
    </section>
  );
}

function LifecyclePanel({
  detail,
  action,
  pending,
  onAction,
}: {
  detail: SpecDetail;
  action: "retire" | "reinstate";
  pending: boolean;
  onAction: () => void;
}) {
  const hasDraft = detail.revisions.some(
    (revision) => revision.state === "draft",
  );
  return (
    <section className="flex flex-col gap-3 rounded-lg border p-4 sm:flex-row sm:items-center sm:justify-between">
      <p className="text-sm text-muted-foreground">
        {action === "retire"
          ? hasDraft
            ? "Retiring excludes this Spec from future Project context and Workflow bindings, and rejects its open draft. It can be reinstated later."
            : "Retiring excludes this Spec from future Project context and Workflow bindings. It can be reinstated later."
          : "Reinstating makes the last approved revision available to future Project context and Workflow bindings."}
      </p>
      <Button
        type="button"
        variant={action === "retire" ? "outline" : "default"}
        disabled={pending}
        onClick={onAction}
      >
        {pending
          ? action === "retire"
            ? "Retiring…"
            : "Reinstating…"
          : action === "retire"
            ? "Retire"
            : "Reinstate"}
      </Button>
    </section>
  );
}

function MutationError({ error }: { error: unknown }) {
  return (
    <Alert variant="destructive">
      <AlertCircle />
      <AlertTitle>Action could not be completed</AlertTitle>
      <AlertDescription>{messageOf(error)}</AlertDescription>
    </Alert>
  );
}

type DiffLine = { kind: "same" | "added" | "removed"; text: string };

function lineDiff(oldText: string, newText: string): DiffLine[] | null {
  const oldLines = oldText.split(/\r?\n/);
  const newLines = newText.split(/\r?\n/);
  const width = newLines.length + 1;
  const cells = (oldLines.length + 1) * width;
  if (cells > 1_000_000) return null;

  const lcs = new Uint32Array(cells);
  for (let i = oldLines.length - 1; i >= 0; i -= 1) {
    for (let j = newLines.length - 1; j >= 0; j -= 1) {
      const current = i * width + j;
      lcs[current] =
        oldLines[i] === newLines[j]
          ? lcs[current + width + 1]! + 1
          : Math.max(lcs[current + width]!, lcs[current + 1]!);
    }
  }

  const result: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < oldLines.length && j < newLines.length) {
    if (oldLines[i] === newLines[j]) {
      result.push({ kind: "same", text: oldLines[i] ?? "" });
      i += 1;
      j += 1;
    } else if (lcs[i * width + j + width]! >= lcs[i * width + j + 1]!) {
      result.push({ kind: "removed", text: oldLines[i] ?? "" });
      i += 1;
    } else {
      result.push({ kind: "added", text: newLines[j] ?? "" });
      j += 1;
    }
  }
  while (i < oldLines.length) {
    result.push({ kind: "removed", text: oldLines[i] ?? "" });
    i += 1;
  }
  while (j < newLines.length) {
    result.push({ kind: "added", text: newLines[j] ?? "" });
    j += 1;
  }
  return result;
}

function revisionLabel(revision: SpecRevision) {
  if (revision.state === "approved" && revision.number !== null)
    return `r${revision.number}`;
  if (revision.state === "superseded" && revision.number !== null)
    return `r${revision.number} · old`;
  return revision.state === "rejected"
    ? "Rejected"
    : revision.state === "submitted"
      ? "Submitted"
      : "Draft";
}

function revisionStateLabel(revision: SpecRevision) {
  if (revision.state === "approved") return `Approved r${revision.number}`;
  if (revision.state === "superseded") return `Superseded r${revision.number}`;
  if (revision.state === "rejected") return "Rejected";
  if (revision.state === "submitted") return "Awaiting approval";
  return "Draft";
}

function formatTime(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.valueOf())
    ? value
    : new Intl.DateTimeFormat(undefined, {
        dateStyle: "medium",
        timeStyle: "short",
      }).format(date);
}
