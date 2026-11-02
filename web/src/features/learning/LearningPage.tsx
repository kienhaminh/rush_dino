import { useEffect, useMemo, useRef, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Pin, X } from "lucide-react";
import { useSearchParams } from "react-router-dom";
import { PageActions } from "@/components/PageActions";
import { QuietIcon } from "@/components/QuietIcon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { ScrollArea } from "@/components/ui/scroll-area";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import { projectKeys, projectsApi } from "../projects/api";
import {
  learningApi,
  learningKeys,
  type DecisionReason,
  type DreamChange,
} from "./api";
import {
  changeView,
  pinLine,
  sortJournal,
  type ChangeView,
} from "./learning-model";
import { SkillProposals } from "./SkillProposals";
import "./learning.css";

const REASONS: { value: DecisionReason; label: string }[] = [
  { value: "wrong", label: "Wrong" },
  { value: "unclear", label: "Unclear" },
  { value: "not_now", label: "Not now" },
];

type Decision =
  | { action: "approve"; change: DreamChange }
  | { action: "reject" | "undo"; change: DreamChange; reason: DecisionReason };

function decide(decision: Decision) {
  if (decision.action === "approve")
    return learningApi.approve(decision.change);
  return learningApi[decision.action](decision.change.id, decision.reason);
}

function Section({
  id,
  title,
  count,
  description,
  children,
}: {
  id: string;
  title: string;
  count: number;
  description: string;
  children: ReactNode;
}) {
  return (
    <section className="learning-section" aria-labelledby={id}>
      <h2 id={id}>
        {title}
        <span className="learning-count">{count}</span>
      </h2>
      <p>{description}</p>
      {children}
    </section>
  );
}

function ReasonMenu({
  label,
  disabled,
  onPick,
}: {
  label: string;
  disabled: boolean;
  onPick: (reason: DecisionReason) => void;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            type="button"
            size="sm"
            variant="ghost"
            disabled={disabled}
            aria-label={`${label}: choose a reason`}
          />
        }
      >
        {label}
      </DropdownMenuTrigger>
      <DropdownMenuContent>
        {REASONS.map((reason) => (
          <DropdownMenuItem
            key={reason.value}
            onClick={() => onPick(reason.value)}
          >
            {reason.label}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function ChangeRow({
  view,
  actions,
}: {
  view: ChangeView;
  actions?: ReactNode;
}) {
  return (
    <li className="learning-row">
      <span className="learning-kind">
        <Badge variant="outline">{view.kind}</Badge>
      </span>
      <div className="learning-row-body">
        <p className="learning-row-text">{view.text}</p>
        {view.was ? <p className="learning-row-note">Was: {view.was}</p> : null}
        {view.note ? <p className="learning-row-note">{view.note}</p> : null}
        {view.appliesTo.length || view.notFor.length ? (
          <div className="learning-examples">
            {view.appliesTo.map((episode) => (
              <span className="learning-applies" key={`y-${episode}`}>
                <Check aria-hidden="true" />
                Applies to: {episode}
              </span>
            ))}
            {view.notFor.map((episode) => (
              <span className="learning-not-for" key={`n-${episode}`}>
                <X aria-hidden="true" />
                Not for: {episode}
              </span>
            ))}
          </div>
        ) : null}
      </div>
      {actions ? <div className="learning-row-actions">{actions}</div> : null}
    </li>
  );
}

export function LearningPage() {
  const client = useQueryClient();
  const [params, setParams] = useSearchParams();
  const scope = params.get("scope") || "global";
  const proposalId = params.get("proposal");
  const navigateReview = (nextScope: string, id?: string | null) => {
    const next = new URLSearchParams();
    if (nextScope !== "global") next.set("scope", nextScope);
    if (id) next.set("proposal", id);
    setParams(next);
  };
  const pendingReviews = useQuery({
    queryKey: learningKeys.pendingSkillReviews,
    queryFn: ({ signal }) => learningApi.pendingSkillReviews(signal),
  });
  const journal = useQuery({
    queryKey: learningKeys.journal(scope),
    queryFn: ({ signal }) => learningApi.journal(scope, signal),
  });
  const records = useQuery({
    queryKey: learningKeys.records(scope),
    queryFn: ({ signal }) => learningApi.records(scope, signal),
  });
  const skillProposals = useQuery({
    queryKey: learningKeys.skillProposals(scope),
    queryFn: ({ signal }) => learningApi.skillProposals(scope, signal),
  });
  const pins = useQuery({
    queryKey: learningKeys.pins,
    queryFn: ({ signal }) => learningApi.pins(signal),
  });
  const projects = useQuery({
    queryKey: projectKeys.all,
    queryFn: ({ signal }) => projectsApi.list(signal),
  });
  const runs = useQuery({
    queryKey: learningKeys.runs(scope),
    queryFn: ({ signal }) => learningApi.runs(scope, signal),
    refetchInterval: (query) =>
      query.state.data?.runs[0]?.status === "running" ? 3000 : false,
  });
  const dreaming = runs.data?.runs[0]?.status === "running";

  // A dream writes its changes when it finishes, so reread the journal then.
  const wasDreaming = useRef(false);
  useEffect(() => {
    if (wasDreaming.current && !dreaming)
      void client.invalidateQueries({ queryKey: learningKeys.all });
    wasDreaming.current = dreaming;
  }, [client, dreaming]);

  const dream = useMutation({
    mutationFn: (dreamScope: string) => learningApi.dream(dreamScope),
    onSettled: (_data, _error, dreamScope) =>
      client.invalidateQueries({ queryKey: learningKeys.runs(dreamScope) }),
  });
  const decision = useMutation({
    mutationFn: decide,
    onSettled: () => client.invalidateQueries({ queryKey: learningKeys.all }),
  });

  const recordsById = useMemo(
    () => new Map((records.data?.records ?? []).map((item) => [item.id, item])),
    [records.data],
  );
  const projectNames = useMemo(
    () =>
      new Map(
        (projects.data?.items ?? []).map((project) => [
          project.id,
          project.name,
        ]),
      ),
    [projects.data],
  );
  const effects = journal.data?.effects ?? {};
  const sorted = sortJournal(journal.data?.changes ?? []);
  const view = (change: DreamChange) =>
    changeView(change, recordsById, effects);
  const busy = (change: DreamChange) =>
    decision.isPending && decision.variables?.change.id === change.id;
  const pinList = (pins.data?.pins ?? []).filter((pin) =>
    scope === "global"
      ? pin.projectId === null
      : pin.projectId === null || pin.projectId === scope,
  );

  return (
    <>
      <PageActions>
        <Button
          type="button"
          size="sm"
          variant="outline"
          disabled={dreaming || dream.isPending}
          onClick={() => dream.mutate(scope)}
        >
          <QuietIcon name="learning" data-icon="inline-start" />
          {dreaming ? "Dreaming…" : "Dream now"}
        </Button>
      </PageActions>
      <ScrollArea
        className="min-h-0 flex-1 overflow-hidden"
        viewportProps={{
          "aria-label": "Learning",
          className: "page learning-page",
          role: "region",
        }}
      >
        <div className="learning">
          <label className="learning-scope">
            <span>Scope</span>
            <select
              value={scope}
              onChange={(event) => navigateReview(event.target.value)}
              aria-label="Learning scope"
            >
              <option value="global">Global</option>
              {scope !== "global" &&
              !projects.data?.items.some((project) => project.id === scope) ? (
                <option value={scope}>Unavailable project</option>
              ) : null}
              {(projects.data?.items ?? []).map((project) => (
                <option key={project.id} value={project.id}>
                  {project.name}
                </option>
              ))}
            </select>
          </label>
          <ErrorNotice
            error={dream.error ?? decision.error ?? projects.error}
          />
          <AsyncContent
            pending={pendingReviews.isPending}
            error={pendingReviews.error}
            retry={() => void pendingReviews.refetch()}
            pendingTitle="Loading pending reviews…"
            errorTitle="Unable to load pending reviews"
          >
            {(pendingReviews.data?.proposals.length ?? 0) > 0 ? (
              <section
                className="learning-section"
                aria-labelledby="pending-reviews-title"
              >
                <h2 id="pending-reviews-title">
                  Pending skill reviews{" "}
                  <span className="learning-count">
                    {pendingReviews.data?.proposals.length}
                  </span>
                </h2>
                <p>Across all scopes, waiting for your review.</p>
                <ul className="learning-rows">
                  {pendingReviews.data?.proposals.map((proposal) => (
                    <li className="learning-row" key={proposal.id}>
                      <div className="learning-row-body">
                        <p className="learning-row-text">{proposal.skill}</p>
                        <p className="learning-row-note">
                          {proposal.scope === "global"
                            ? "Global"
                            : (projectNames.get(proposal.scope) ??
                              "Unavailable project")}{" "}
                          · {proposal.rationale}
                        </p>
                      </div>
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        onClick={() =>
                          navigateReview(proposal.scope, proposal.id)
                        }
                      >
                        Review
                      </Button>
                    </li>
                  ))}
                </ul>
              </section>
            ) : null}
          </AsyncContent>
          <AsyncContent
            pending={skillProposals.isPending}
            error={skillProposals.error}
            retry={() => void skillProposals.refetch()}
            pendingTitle="Loading skill proposals…"
            errorTitle="Unable to load skill proposals"
          >
            <SkillProposals
              key={`${scope}:${proposalId ?? ""}`}
              selectedId={proposalId}
              onSelect={(id) => navigateReview(scope, id)}
              proposals={skillProposals.data?.proposals ?? []}
              skipped={skillProposals.data?.skippedObservations ?? []}
            />
          </AsyncContent>
          <AsyncContent
            pending={journal.isPending || records.isPending || pins.isPending}
            error={journal.error ?? records.error ?? pins.error}
            retry={() => {
              void journal.refetch();
              void records.refetch();
              void pins.refetch();
            }}
            pendingTitle="Loading learning…"
            errorTitle="Unable to load learning"
          >
            <Section
              id="learning-proposed"
              title="Proposed changes"
              count={sorted.proposed.length}
              description={
                scope === "global"
                  ? "These changes reach Main, the team or every Project, so nothing changes until you approve them. Unanswered ones expire as not now."
                  : "Changes proposed for this Project. Unanswered proposals expire as not now."
              }
            >
              {sorted.proposed.length ? (
                <ul className="learning-rows">
                  {sorted.proposed.map((change) => (
                    <ChangeRow
                      key={change.id}
                      view={view(change)}
                      actions={
                        <>
                          <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            disabled={busy(change)}
                            onClick={() =>
                              decision.mutate({ action: "approve", change })
                            }
                          >
                            Approve
                          </Button>
                          <ReasonMenu
                            label="Reject"
                            disabled={busy(change)}
                            onPick={(reason) =>
                              decision.mutate({
                                action: "reject",
                                change,
                                reason,
                              })
                            }
                          />
                        </>
                      }
                    />
                  ))}
                </ul>
              ) : (
                <p className="learning-empty">Nothing waits for you.</p>
              )}
            </Section>
            {sorted.waiting.length ? (
              <Section
                id="learning-waiting"
                title="Waiting for another example"
                count={sorted.waiting.length}
                description="Guidance is tested on an example it was not written from, so it waits for a second one."
              >
                <ul className="learning-rows">
                  {sorted.waiting.map((change) => (
                    <ChangeRow key={change.id} view={view(change)} />
                  ))}
                </ul>
              </Section>
            ) : null}
            <Section
              id="learning-pins"
              title="Pinned instructions"
              count={pinList.length}
              description="Your instructions, quoted as you said them. RushDino follows them until you change them."
            >
              {pinList.length ? (
                <ul className="learning-rows">
                  {pinList.map((pin) => (
                    <li className="learning-row" key={pin.id}>
                      <Pin className="learning-pin" aria-hidden="true" />
                      <div className="learning-row-body">
                        <p className="learning-row-text">{pin.text}</p>
                        <p className="learning-row-note">
                          {pinLine(pin, projectNames)}
                        </p>
                      </div>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="learning-empty">No pinned instructions yet.</p>
              )}
            </Section>
            {sorted.decided.length ? (
              <Section
                id="learning-changes"
                title="Changes"
                count={sorted.decided.length}
                description="What dreams applied and what you decided. Undo puts a change back and tells RushDino why."
              >
                <ul className="learning-rows">
                  {sorted.decided.map((change) => {
                    const shown = view(change);
                    return (
                      <ChangeRow
                        key={change.id}
                        view={shown}
                        actions={
                          <>
                            <Badge
                              variant={
                                change.status === "applied" ||
                                change.status === "approved"
                                  ? "success"
                                  : "secondary"
                              }
                            >
                              {shown.outcome}
                            </Badge>
                            {shown.canUndo ? (
                              <ReasonMenu
                                label="Undo"
                                disabled={busy(change)}
                                onPick={(reason) =>
                                  decision.mutate({
                                    action: "undo",
                                    change,
                                    reason,
                                  })
                                }
                              />
                            ) : null}
                          </>
                        }
                      />
                    );
                  })}
                </ul>
              </Section>
            ) : null}
          </AsyncContent>
        </div>
      </ScrollArea>
    </>
  );
}
