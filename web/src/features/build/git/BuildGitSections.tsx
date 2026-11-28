import type { ReactNode } from "react";
import { FileText, GitBranch, GitPullRequest } from "lucide-react";
import { cn } from "cn";
import { StatusDot, type StatusDotStatus } from "@/components/ui/status-dot";
import type {
  BuildChangesStatus,
  BuildCheck,
  BuildGitStatus,
  BuildGitUnavailableReason,
  BuildPullRequest,
  BuildReview,
} from "../api";
import { durationText } from "../buildMeta";
import {
  InspectorRow as Row,
  InspectorSection,
  RowText,
} from "@/components/spaces/InspectorSection";

const reasonText: Record<BuildGitUnavailableReason, string> = {
  no_branch:
    "No session branch: the project folder is not a git repository's top level.",
  invalid_branch: "The branch name is not one RushDino reads.",
  no_folder: "The project folder is missing.",
  git_missing: "git is not installed.",
  git_failed: "git could not compare the branch with its base.",
  no_github_remote: "The project has no GitHub origin.",
  gh_missing: "Install the GitHub CLI (gh) to see the pull request.",
  gh_signed_out: "Sign in with gh auth login to see the pull request.",
  gh_failed: "The GitHub CLI could not read the pull request.",
};

/** Pull request, Checks, Reviews and Changes for the session branch, from git and `gh`. */
export function BuildGitSections({
  status,
  loading,
  branch,
  base,
  onOpenDiff,
}: {
  status?: BuildGitStatus;
  loading: boolean;
  branch?: string | null;
  base: string;
  onOpenDiff?: (path: string) => void;
}) {
  const prStatus = status?.pullRequest;
  const pr = prStatus?.state === "found" ? prStatus.pr : undefined;
  return (
    <>
      <InspectorSection
        label="Pull request"
        action={
          pr?.url ? (
            <a
              href={pr.url}
              target="_blank"
              rel="noreferrer"
              className="text-xs text-subtle-foreground no-underline hover:text-foreground"
            >
              GitHub ↗
            </a>
          ) : null
        }
      >
        {pr ? (
          <PullRequestRows pr={pr} />
        ) : (
          <Row>
            <GitBranch
              className="size-4 shrink-0 text-icon"
              aria-hidden="true"
            />
            <RowText
              title={branch ? `${branch} → ${base}` : "No branch"}
              titleHint={branch ?? undefined}
              titleClassName="font-mono text-xs"
              meta={
                loading
                  ? "Reading git…"
                  : prStatus?.state === "unavailable"
                    ? reasonText[prStatus.reason]
                    : prStatus?.state === "none"
                      ? "No pull request yet"
                      : undefined
              }
            />
          </Row>
        )}
      </InspectorSection>
      {pr ? (
        <>
          <ChecksSection checks={pr.checks} />
          <ReviewsSection reviews={pr.reviews} />
        </>
      ) : null}
      <ChangesSection
        changes={status?.changes}
        loading={loading}
        onOpenDiff={onOpenDiff}
      />
    </>
  );
}

function PullRequestRows({ pr }: { pr: BuildPullRequest }) {
  const merge = mergeLine(pr);
  return (
    <>
      <div className="flex items-start gap-2.5 px-3 py-2.5 text-sm">
        <StatePill pr={pr} />
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span
            className="truncate font-medium text-foreground"
            title={pr.title}
          >
            #{pr.number} {pr.title}
          </span>
          <span className="truncate font-mono text-xs text-subtle-foreground">
            {pr.headBranch} → {pr.baseBranch}
          </span>
        </span>
      </div>
      {merge ? (
        <div className="flex items-center gap-2.5 px-3 py-2 text-sm">
          <StatusDot status={merge.tone} />
          <RowText title={merge.title} meta={merge.meta} />
        </div>
      ) : null}
    </>
  );
}

function StatePill({ pr }: { pr: BuildPullRequest }) {
  const label =
    pr.state === "merged"
      ? "Merged"
      : pr.state === "closed"
        ? "Closed"
        : pr.isDraft
          ? "Draft"
          : "Open";
  const tone =
    label === "Open"
      ? "bg-success/14 text-success"
      : label === "Merged"
        ? "bg-signal/14 text-signal"
        : "bg-muted text-muted-foreground";
  return (
    <span
      className={cn(
        "mt-px inline-flex h-5 shrink-0 items-center gap-1 rounded-full px-1.75 text-xs leading-none font-medium",
        tone,
      )}
    >
      <GitPullRequest className="size-3" aria-hidden="true" />
      {label}
    </span>
  );
}

/** Whether GitHub would let the PR merge, in the design's "Ready to merge" line. */
function mergeLine(
  pr: BuildPullRequest,
): { tone: StatusDotStatus; title: string; meta: string } | null {
  if (pr.state !== "open") return null;
  if (pr.isDraft)
    return {
      tone: "idle",
      title: "Draft",
      meta: "Mark it ready on GitHub to merge",
    };
  if (pr.mergeable === "conflicting")
    return {
      tone: "failed",
      title: "Has conflicts",
      meta: "Resolve them before merging",
    };
  switch (pr.mergeState) {
    case "clean":
      return {
        tone: "done",
        title: "Ready to merge",
        meta: "No conflicts · branch up to date",
      };
    case "has_hooks":
      return { tone: "done", title: "Ready to merge", meta: "No conflicts" };
    case "behind":
      return {
        tone: "waiting",
        title: "Behind base",
        meta: "No conflicts · update the branch",
      };
    case "blocked":
      return {
        tone: "waiting",
        title: "Blocked",
        meta: "Required checks or reviews are missing",
      };
    case "unstable":
      return {
        tone: "waiting",
        title: "Checks not passing",
        meta: "No conflicts",
      };
    default:
      return {
        tone: "idle",
        title: "Checking mergeability",
        meta: "GitHub is still working it out",
      };
  }
}

function ChecksSection({ checks }: { checks: BuildCheck[] }) {
  const passed = checks.filter((check) => check.result === "passed").length;
  return (
    <InspectorSection
      label="Checks"
      action={
        checks.length ? (
          <span
            className={cn(
              "text-xs tabular-nums",
              passed === checks.length
                ? "text-success"
                : "text-subtle-foreground",
            )}
          >
            {passed}/{checks.length} passed
          </span>
        ) : null
      }
    >
      {checks.length === 0 ? (
        <Row>
          <span className="text-muted-foreground">
            No checks on this pull request.
          </span>
        </Row>
      ) : (
        checks.map((check, index) => (
          <Row key={`${check.name}-${index}`}>
            <ResultIcon result={check.result} />
            <RowText
              title={
                check.workflow
                  ? `${check.workflow} / ${check.name}`
                  : check.name
              }
              meta={checkMeta(check)}
            />
            {check.url ? (
              <a
                href={check.url}
                target="_blank"
                rel="noreferrer"
                className="ml-auto shrink-0 text-xs text-subtle-foreground no-underline hover:text-foreground"
              >
                Logs
              </a>
            ) : null}
          </Row>
        ))
      )}
    </InspectorSection>
  );
}

const resultLabel: Record<BuildCheck["result"], string> = {
  passed: "Passed",
  failed: "Failed",
  pending: "Running",
  skipped: "Skipped",
  neutral: "Neutral",
  cancelled: "Cancelled",
};

function checkMeta(check: BuildCheck): string {
  const duration = durationText(check.startedAt, check.completedAt);
  return duration && check.result !== "pending"
    ? `${resultLabel[check.result]} · ${duration}`
    : resultLabel[check.result];
}

function ResultIcon({
  result,
}: {
  result: BuildCheck["result"] | "approved" | "changes_requested";
}) {
  if (result === "pending")
    return (
      <span
        role="img"
        aria-label="Running"
        className="m-px size-3.5 shrink-0 animate-spin rounded-full border-2 border-muted border-t-muted-foreground motion-reduce:animate-none"
      />
    );
  const ok = result === "passed" || result === "approved";
  const bad = result === "failed" || result === "changes_requested";
  return (
    <svg
      viewBox="0 0 16 16"
      className={cn(
        "size-4 shrink-0",
        ok ? "fill-success" : bad ? "fill-destructive" : "fill-icon",
      )}
      role="img"
      aria-label={ok ? "Passed" : bad ? "Failed" : "Skipped"}
    >
      <circle cx="8" cy="8" r="7" />
      <path
        d={ok ? "m5 8.2 2 2 4-4.2" : bad ? "m5.5 5.5 5 5m0-5-5 5" : "M5 8h6"}
        fill="none"
        className="stroke-signal-foreground"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

const reviewLabel: Record<string, string> = {
  approved: "Approved",
  changes_requested: "Changes requested",
  commented: "Commented",
  dismissed: "Dismissed",
};

function ReviewsSection({ reviews }: { reviews: BuildReview[] }) {
  return (
    <InspectorSection label="Reviews">
      {reviews.length === 0 ? (
        <Row>
          <span className="text-muted-foreground">No reviews yet.</span>
        </Row>
      ) : (
        reviews.map((review) => (
          <Row key={review.author}>
            <Initial name={review.author} />
            <RowText
              title={review.author}
              meta={reviewLabel[review.state] ?? review.state}
            />
            {review.state === "approved" ||
            review.state === "changes_requested" ? (
              <ResultIcon result={review.state} />
            ) : null}
          </Row>
        ))
      )}
    </InspectorSection>
  );
}

function Initial({ name }: { name: string }) {
  return (
    <span
      aria-hidden="true"
      className="grid size-5 shrink-0 place-items-center rounded-full bg-accent text-xs font-medium text-accent-foreground uppercase"
    >
      {name.slice(0, 1)}
    </span>
  );
}

function ChangesSection({
  changes,
  loading,
  onOpenDiff,
}: {
  changes?: BuildChangesStatus;
  loading: boolean;
  onOpenDiff?: (path: string) => void;
}) {
  const ready = changes?.state === "ready" ? changes : undefined;
  let body: ReactNode;
  if (ready && ready.files.length > 0) {
    body = (
      <>
        {ready.files.map((file) =>
          onOpenDiff ? (
            <button
              key={file.path}
              type="button"
              onClick={() => onOpenDiff(file.path)}
              aria-label={`Open the diff of ${file.path}`}
              className="flex min-h-[38px] w-full items-center gap-2.5 px-3 py-1.5 text-left text-sm hover:bg-item"
            >
              <FileText
                className="size-4 shrink-0 text-icon"
                aria-hidden="true"
              />
              <RowText
                title={file.path.split("/").pop() || file.path}
                titleHint={file.path}
                titleClassName="font-mono text-xs"
              />
              <span className="ml-auto shrink-0 text-xs tabular-nums">
                {file.added === null ? (
                  <span className="text-subtle-foreground">binary</span>
                ) : (
                  <>
                    {file.added ? (
                      <span className="text-success">+{file.added}</span>
                    ) : null}
                    {file.added && file.deleted ? " " : null}
                    {file.deleted ? (
                      <span className="text-destructive">−{file.deleted}</span>
                    ) : null}
                  </>
                )}
              </span>
            </button>
          ) : (
            <Row key={file.path}>
              <FileText
                className="size-4 shrink-0 text-icon"
                aria-hidden="true"
              />
              <RowText
                title={file.path.split("/").pop() || file.path}
                titleHint={file.path}
                titleClassName="font-mono text-xs"
              />
              <span className="ml-auto shrink-0 text-xs tabular-nums">
                {file.added === null ? (
                  <span className="text-subtle-foreground">binary</span>
                ) : (
                  <>
                    {file.added ? (
                      <span className="text-success">+{file.added}</span>
                    ) : null}
                    {file.added && file.deleted ? " " : null}
                    {file.deleted ? (
                      <span className="text-destructive">−{file.deleted}</span>
                    ) : null}
                  </>
                )}
              </span>
            </Row>
          ),
        )}
        {ready.totalFiles > ready.files.length ? (
          <Row>
            <span className="text-muted-foreground">
              and {ready.totalFiles - ready.files.length} more files
            </span>
          </Row>
        ) : null}
      </>
    );
  } else {
    body = (
      <Row>
        <span className="text-muted-foreground">
          {loading
            ? "Reading git…"
            : ready
              ? "No commits on this branch yet."
              : changes?.state === "unavailable"
                ? reasonText[changes.reason]
                : "Changes are not available."}
        </span>
      </Row>
    );
  }
  return (
    <InspectorSection
      label="Changes"
      action={
        ready && ready.totalFiles > 0 ? (
          <span className="text-xs tabular-nums">
            {ready.totalFiles} {ready.totalFiles === 1 ? "file" : "files"}
          </span>
        ) : null
      }
    >
      {body}
    </InspectorSection>
  );
}
