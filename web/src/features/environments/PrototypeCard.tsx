import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ExternalLink, GitMerge, GitPullRequest, Trash2 } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Field, FieldContent, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Modal } from "@/components/Modal";
import { messageOf } from "../../lib/http";
import {
  environmentKeys,
  environmentsApi,
  type Environment,
  type HandoffAction,
  type HandoffPreflight,
} from "./api";
import {
  handoffBlockers,
  handoffWarnings,
  isFinal,
  refusalText,
  shortCommit,
} from "./handoff";

const stateLabel: Record<Environment["state"], string> = {
  provisioning: "Setting up",
  ready: "Running",
  stopped: "Stopped",
  failed: "Failed",
  handed_off: "Merged",
  discarded: "Discarded",
};

function stateVariant(state: Environment["state"]) {
  if (state === "ready") return "default" as const;
  if (state === "failed") return "destructive" as const;
  if (state === "handed_off") return "secondary" as const;
  return "outline" as const;
}

/** The runnable prototypes a Task's Workflows created, each with its handoff. */
export function TaskPrototypes({ taskId }: { taskId: string }) {
  const environments = useQuery({
    queryKey: environmentKeys.task(taskId),
    queryFn: ({ signal }) => environmentsApi.forTask(taskId, signal),
    refetchInterval: (query) =>
      query.state.data?.items.some((item) => item.state === "provisioning")
        ? 3000
        : false,
  });
  const items = environments.data?.items ?? [];
  if (!items.length) return null;
  return (
    <section className="space-y-3" aria-label="Prototypes">
      <div>
        <h2 className="text-lg font-semibold">Prototype</h2>
        <p className="text-sm text-muted-foreground">
          Try the change in its own checkout and database, then choose how to
          hand it off.
        </p>
      </div>
      {items.map((environment) => (
        <PrototypeCard
          key={environment.id}
          taskId={taskId}
          environment={environment}
        />
      ))}
    </section>
  );
}

function PrototypeCard({
  taskId,
  environment,
}: {
  taskId: string;
  environment: Environment;
}) {
  const client = useQueryClient();
  const [error, setError] = useState("");
  const [logService, setLogService] = useState<string | null>(null);
  const [choice, setChoice] = useState<HandoffAction | null>(null);
  const final = isFinal(environment);
  const preflight = useQuery({
    queryKey: environmentKeys.preflight(environment.id),
    queryFn: ({ signal }) => environmentsApi.preflight(environment.id, signal),
    enabled: !final && environment.state !== "provisioning",
  });
  const logs = useQuery({
    queryKey: environmentKeys.logs(environment.id, logService ?? ""),
    queryFn: ({ signal }) =>
      environmentsApi.logs(environment.id, logService ?? "", signal),
    enabled: Boolean(logService),
  });
  const refresh = () =>
    Promise.all([
      client.invalidateQueries({ queryKey: environmentKeys.task(taskId) }),
      client.invalidateQueries({
        queryKey: environmentKeys.preflight(environment.id),
      }),
    ]);
  const lifecycle = useMutation({
    mutationFn: async (action: "start" | "stop" | "restart") => {
      if (action !== "start") await environmentsApi.stop(environment.id);
      if (action !== "stop") await environmentsApi.start(environment.id);
    },
    onMutate: () => setError(""),
    onError: (failure) => setError(refusalText(messageOf(failure))),
    onSettled: refresh,
  });
  const busy = lifecycle.isPending || environment.state === "provisioning";
  const link = environment.url ?? environment.direct_url;

  return (
    <article
      className="min-w-0 space-y-4 rounded-lg border bg-card p-4 [overflow-wrap:anywhere]"
      aria-label={`Prototype ${environment.id}`}
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="font-semibold">{environment.branch}</h3>
            <Badge variant={stateVariant(environment.state)}>
              {stateLabel[environment.state]}
            </Badge>
            {environment.data_strategy !== "none" ? (
              <Badge variant="outline">Own database</Badge>
            ) : null}
          </div>
          <p className="text-sm text-muted-foreground">
            Commit {shortCommit(environment.candidate_commit)} · from{" "}
            {environment.base_ref ?? shortCommit(environment.base_commit)}
          </p>
        </div>
        {link && !final ? (
          <a
            className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-primary px-3 text-sm font-medium text-primary-foreground outline-none hover:bg-primary/90 focus-visible:ring-2 focus-visible:ring-ring"
            href={link}
            target="_blank"
            rel="noreferrer"
          >
            Open prototype
            <ExternalLink className="size-4" aria-hidden="true" />
          </a>
        ) : null}
      </div>

      {environment.pr_url ? (
        <p className="text-sm">
          Pull request:{" "}
          <a
            className="font-medium underline underline-offset-4"
            href={environment.pr_url}
            target="_blank"
            rel="noreferrer"
          >
            {environment.pr_url}
          </a>
        </p>
      ) : null}
      {preflight.data?.stale ? (
        <p
          role="status"
          className="rounded-md bg-[var(--attention-surface)] p-3 text-sm"
        >
          The prototype runs an older commit than its branch. Restart it to try
          the latest change.
        </p>
      ) : null}
      {preflight.data?.worktree_dirty ? (
        <p
          role="status"
          className="rounded-md bg-[var(--attention-surface)] p-3 text-sm"
        >
          The prototype has uncommitted changes.
        </p>
      ) : null}
      {environment.error ? (
        <p role="alert" className="rounded-md bg-destructive/10 p-3 text-sm">
          {environment.error}
        </p>
      ) : null}
      {final ? (
        <p className="text-sm text-muted-foreground">
          {environment.state === "handed_off"
            ? `Merged into ${environment.base_ref ?? "its base"}.`
            : "Discarded; the branch is kept."}{" "}
          Its checkout and database are removed
          {environment.expires_at
            ? `; this record goes on ${new Date(environment.expires_at).toLocaleDateString()}.`
            : "."}
        </p>
      ) : (
        <>
          <ul className="space-y-1 text-sm" aria-label="Services">
            {environment.services.map((service) => (
              <li
                key={service.name}
                className="flex flex-wrap items-center gap-2"
              >
                <span className="font-medium">{service.name}</span>
                <span className="text-muted-foreground">
                  {service.state}
                  {service.port ? ` · port ${service.port}` : ""}
                </span>
                <Button
                  size="xs"
                  variant="ghost"
                  aria-expanded={logService === service.name}
                  onClick={() =>
                    setLogService(
                      logService === service.name ? null : service.name,
                    )
                  }
                >
                  {logService === service.name ? "Hide log" : "Log"}
                </Button>
              </li>
            ))}
          </ul>
          {logService ? (
            <pre
              className="max-h-48 overflow-auto rounded-md bg-muted/50 p-3 text-xs"
              aria-label={`${logService} log`}
            >
              {logs.isLoading
                ? "Loading…"
                : logs.data?.text || "No output yet."}
            </pre>
          ) : null}
          <div className="flex flex-wrap items-center gap-2">
            {environment.state === "ready" ? (
              <>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => lifecycle.mutate("restart")}
                >
                  Restart
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => lifecycle.mutate("stop")}
                >
                  Stop
                </Button>
              </>
            ) : (
              <Button
                size="sm"
                variant="outline"
                disabled={busy}
                onClick={() => lifecycle.mutate("start")}
              >
                Start
              </Button>
            )}
            {lifecycle.isPending ? <Spinner /> : null}
            <span className="mx-1 h-5 w-px bg-border" aria-hidden="true" />
            <Button
              size="sm"
              disabled={busy || !preflight.data}
              onClick={() => setChoice("pull_request")}
            >
              <GitPullRequest aria-hidden="true" />
              {environment.pr_url ? "Pull request" : "Create draft PR"}
            </Button>
            <Button
              size="sm"
              variant="outline"
              disabled={busy || !preflight.data}
              onClick={() => setChoice("merge")}
            >
              <GitMerge aria-hidden="true" />
              Merge
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={busy || !preflight.data}
              onClick={() => setChoice("discard")}
            >
              <Trash2 aria-hidden="true" />
              Discard
            </Button>
          </div>
        </>
      )}
      {error ? (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      ) : null}
      {choice && preflight.data ? (
        <HandoffDialog
          environment={environment}
          preflight={preflight.data}
          action={choice}
          onClose={() => setChoice(null)}
          onDone={refresh}
        />
      ) : null}
    </article>
  );
}

const titles: Record<HandoffAction, string> = {
  pull_request: "Create a draft pull request",
  merge: "Merge the prototype",
  discard: "Discard the prototype",
};

function HandoffDialog({
  environment,
  preflight,
  action,
  onClose,
  onDone,
}: {
  environment: Environment;
  preflight: HandoffPreflight;
  action: HandoffAction;
  onClose: () => void;
  onDone: () => Promise<unknown>;
}) {
  const [base, setBase] = useState(preflight.base_ref ?? "");
  const [deleteBranch, setDeleteBranch] = useState(false);
  const [error, setError] = useState("");
  const [compareUrl, setCompareUrl] = useState<string | null>(null);
  const handoff = useMutation({
    mutationFn: () =>
      environmentsApi.handoff(environment.id, {
        action,
        base: base || undefined,
        delete_branch: action === "discard" ? deleteBranch : undefined,
      }),
    onMutate: () => setError(""),
    onError: (failure) => setError(refusalText(messageOf(failure))),
    onSuccess: async (result) => {
      await onDone();
      if (result.outcome.compare_url) setCompareUrl(result.outcome.compare_url);
      else onClose();
    },
  });
  const blockers = handoffBlockers(action, preflight, base);
  const warnings = handoffWarnings(action, preflight);
  const existingPr = action === "pull_request" ? preflight.pr_url : null;

  return (
    <Modal
      title={titles[action]}
      busy={handoff.isPending}
      onClose={onClose}
      footer={
        <div className="flex flex-wrap justify-end gap-2">
          <Button
            variant="ghost"
            disabled={handoff.isPending}
            onClick={onClose}
          >
            {compareUrl ? "Close" : "Cancel"}
          </Button>
          {compareUrl ? (
            <a
              className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-primary px-3 text-sm font-medium text-primary-foreground"
              href={compareUrl}
              target="_blank"
              rel="noreferrer"
            >
              Open compare page
              <ExternalLink className="size-4" aria-hidden="true" />
            </a>
          ) : existingPr ? (
            <a
              className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-primary px-3 text-sm font-medium text-primary-foreground"
              href={existingPr}
              target="_blank"
              rel="noreferrer"
            >
              Open pull request
              <ExternalLink className="size-4" aria-hidden="true" />
            </a>
          ) : (
            <Button
              variant={action === "discard" ? "destructive" : "default"}
              disabled={handoff.isPending || blockers.length > 0}
              onClick={() => handoff.mutate()}
            >
              {handoff.isPending ? <Spinner /> : null}
              {action === "pull_request"
                ? "Push and create draft"
                : action === "merge"
                  ? `Merge into ${base || "base"}`
                  : "Discard"}
            </Button>
          )}
        </div>
      }
    >
      <div className="space-y-3 text-sm">
        <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1">
          <dt className="text-muted-foreground">Branch</dt>
          <dd className="font-mono text-xs leading-5">{environment.branch}</dd>
          {action === "pull_request" ? (
            <>
              <dt className="text-muted-foreground">Remote</dt>
              <dd className="font-mono text-xs leading-5">
                {preflight.remote_url ?? "none"}
              </dd>
            </>
          ) : null}
          {action === "merge" ? (
            <>
              <dt className="text-muted-foreground">Project folder</dt>
              <dd>on {preflight.checkout_branch ?? "a detached HEAD"}</dd>
            </>
          ) : null}
        </dl>
        {action !== "discard" ? (
          <Field>
            <FieldLabel htmlFor="prototype-base-branch">
              {action === "merge" ? "Merge into" : "Base branch"}
            </FieldLabel>
            <Input
              id="prototype-base-branch"
              aria-label="Base branch"
              value={base}
              placeholder="main"
              disabled={Boolean(existingPr)}
              onChange={(event) => setBase(event.target.value.trim())}
            />
          </Field>
        ) : null}
        {action === "pull_request" ? (
          existingPr ? (
            <p>
              This branch already has a pull request; nothing new is opened.
            </p>
          ) : preflight.gh === "missing" ? (
            <p>
              RushDino pushes the branch to origin. GitHub CLI is not installed,
              so you open the draft pull request on the compare page.
            </p>
          ) : (
            <p>
              RushDino pushes the branch to origin and opens a{" "}
              <strong>draft</strong> pull request against {base || "the base"}{" "}
              with your GitHub CLI login. The prototype keeps running.
            </p>
          )
        ) : null}
        {action === "merge" ? (
          <p>
            RushDino first merges {base || "the base"} into the prototype, so a
            conflict stops there, then merges the branch into {base || "it"} in
            your project folder with a merge commit. Git hooks such as
            post-merge run outside the sandbox. The prototype&apos;s checkout
            and database are removed afterwards; the branch is kept.
          </p>
        ) : null}
        {action === "discard" ? (
          <>
            <p>
              The prototype stops and its checkout and database are deleted. The
              branch {environment.branch} is kept unless you delete it below.
            </p>
            {preflight.branch_merged ? (
              <Field orientation="horizontal">
                <Checkbox
                  id="delete-merged-branch"
                  checked={deleteBranch}
                  onCheckedChange={(checked) =>
                    setDeleteBranch(checked === true)
                  }
                  aria-label="Also delete the merged branch"
                />
                <FieldContent>
                  <FieldLabel htmlFor="delete-merged-branch">
                    Also delete the branch (it is merged into{" "}
                    {preflight.base_ref ?? "its base"})
                  </FieldLabel>
                </FieldContent>
              </Field>
            ) : null}
          </>
        ) : null}
        {warnings.map((warning) => (
          <p
            key={warning}
            className="rounded-md bg-[var(--attention-surface)] p-2"
          >
            {warning}
          </p>
        ))}
        {!existingPr && blockers.length ? (
          <ul
            className="list-disc space-y-1 pl-5 text-destructive"
            aria-label="Blocked by"
          >
            {blockers.map((blocker) => (
              <li key={blocker}>{blocker}</li>
            ))}
          </ul>
        ) : null}
        {compareUrl ? (
          <p role="status">
            The branch is pushed. Open the compare page to create the draft.
          </p>
        ) : null}
        {error ? (
          <p role="alert" className="text-destructive">
            {error}
          </p>
        ) : null}
      </div>
    </Modal>
  );
}
