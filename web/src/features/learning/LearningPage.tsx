import { useEffect, useMemo, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Pin, X } from "lucide-react";
import { useSearchParams } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { ScrollArea } from "@/components/ui/scroll-area";
import { AsyncContent } from "../../components/AsyncContent";
import { learningApi, learningKeys, type DreamChange } from "./api";
import {
  changeView,
  pinLine,
  sortJournal,
  type ChangeView,
} from "./learning-model";
import { SkillProposals } from "./SkillProposals";
import "./learning.css";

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

function ChangeRow({ view }: { view: ChangeView }) {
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
      {view.outcome ? <Badge variant="secondary">{view.outcome}</Badge> : null}
    </li>
  );
}

export function LearningPage() {
  const client = useQueryClient();
  const [params, setParams] = useSearchParams();
  const proposalId = params.get("proposal");
  const journal = useQuery({
    queryKey: learningKeys.journal,
    queryFn: ({ signal }) => learningApi.journal(signal),
  });
  const records = useQuery({
    queryKey: learningKeys.records,
    queryFn: ({ signal }) => learningApi.records(signal),
  });
  const skillProposals = useQuery({
    queryKey: learningKeys.skillProposals,
    queryFn: ({ signal }) => learningApi.skillProposals(signal),
  });
  const pins = useQuery({
    queryKey: learningKeys.pins,
    queryFn: ({ signal }) => learningApi.pins(signal),
  });
  const runs = useQuery({
    queryKey: learningKeys.runs,
    queryFn: ({ signal }) => learningApi.runs(signal),
    refetchInterval: (query) =>
      query.state.data?.runs[0]?.status === "running" ? 3000 : 15000,
  });
  const latest = runs.data?.runs[0];
  // Scheduled dreams can start and finish while this journal stays open.
  useEffect(() => {
    for (const queryKey of [
      learningKeys.journal,
      learningKeys.records,
      learningKeys.skillProposals,
      learningKeys.pins,
    ])
      void client.invalidateQueries({ queryKey });
  }, [client, latest?.id, latest?.status]);

  const recordsById = useMemo(
    () => new Map((records.data?.records ?? []).map((item) => [item.id, item])),
    [records.data],
  );
  const sorted = sortJournal(journal.data?.changes ?? []);
  const view = (change: DreamChange) =>
    changeView(change, recordsById, journal.data?.effects ?? {});
  const pinList = pins.data?.pins ?? [];

  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Learning",
        className: "page learning-page",
        role: "region",
      }}
    >
      <div className="learning">
        <AsyncContent
          pending={runs.isPending}
          error={runs.error}
          retry={() => void runs.refetch()}
          pendingTitle="Loading dream history…"
          errorTitle="Unable to load dream history"
        >
          <Section
            id="learning-runs"
            title="Dream history"
            count={runs.data?.runs.length ?? 0}
            description="Dreams run automatically overnight or while idle. This page only shows their activity and results."
          >
            {runs.data?.runs.length ? (
              <ul className="learning-rows">
                {runs.data.runs.map((run) => (
                  <li className="learning-row" key={run.id}>
                    <div className="learning-row-body">
                      <p className="learning-row-text">
                        {new Date(run.startedAt).toLocaleString()}
                      </p>
                      <p className="learning-row-note">
                        {run.trigger === "schedule"
                          ? "Scheduled"
                          : "Manual (historical)"}
                        {run.finishedAt
                          ? ` · Finished ${new Date(run.finishedAt).toLocaleString()}`
                          : ""}
                      </p>
                      {run.detail ? (
                        <p className="learning-row-note">{run.detail}</p>
                      ) : null}
                    </div>
                    <Badge
                      variant={
                        run.status === "failed" ? "destructive" : "secondary"
                      }
                    >
                      {run.status}
                    </Badge>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="learning-empty">No dreams recorded yet.</p>
            )}
          </Section>
        </AsyncContent>
        <AsyncContent
          pending={skillProposals.isPending}
          error={skillProposals.error}
          retry={() => void skillProposals.refetch()}
          pendingTitle="Loading skill proposals…"
          errorTitle="Unable to load skill proposals"
        >
          <SkillProposals
            selectedId={proposalId}
            onSelect={(id) => {
              const next = new URLSearchParams();
              if (id) next.set("proposal", id);
              setParams(next);
            }}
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
            description="Recorded proposals awaiting approval. Nothing is applied automatically when approval is required."
          >
            {sorted.proposed.length ? (
              <ul className="learning-rows">
                {sorted.proposed.map((change) => (
                  <ChangeRow key={change.id} view={view(change)} />
                ))}
              </ul>
            ) : (
              <p className="learning-empty">No pending proposals.</p>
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
                      <p className="learning-row-note">{pinLine(pin)}</p>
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
              description="Recorded outcomes and measured effects of past dreams."
            >
              <ul className="learning-rows">
                {sorted.decided.map((change) => (
                  <ChangeRow key={change.id} view={view(change)} />
                ))}
              </ul>
            </Section>
          ) : null}
        </AsyncContent>
      </div>
    </ScrollArea>
  );
}
