import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { type SkillObservation, type SkillProposal } from "./api";

function evidenceSource(observation: SkillObservation): string {
  const provenance: Record<string, string> = {
    user: "User",
    system: "System",
    agent: "Agent",
    third_party: "Third party",
  };
  const kinds: Record<string, string> = {
    feedback: "Feedback",
    correction: "Correction",
    trace: "Trace",
    agent_note: "Agent note",
    question_answer: "Question and answer",
    rejection: "Rejection",
  };
  const source = observation.evidence?.conversationId
    ? "Conversation"
    : observation.evidence?.inputRequestId
      ? "Question"
      : observation.evidence?.toolCallId || observation.evidence?.spanId
        ? "Tool activity"
        : observation.evidence?.documentVersion
          ? "Document"
          : undefined;
  return [
    observation.provenance && provenance[observation.provenance],
    observation.kind && kinds[observation.kind],
    source,
  ]
    .filter(Boolean)
    .join(" · ");
}

export function SkillProposals({
  proposals,
  skipped,
  selectedId,
  onSelect,
}: {
  proposals: SkillProposal[];
  skipped: { id: string; content: string }[];
  selectedId: string | null;
  onSelect: (id: string | null) => void;
}) {
  const current = proposals.find((proposal) => proposal.id === selectedId);
  return (
    <section
      className="learning-section"
      aria-labelledby="skill-proposals-title"
    >
      <h2 id="skill-proposals-title">
        Skill proposals{" "}
        <span className="learning-count">{proposals.length}</span>
      </h2>
      <p>
        Suggested skill changes and their evidence. No files are changed here.
      </p>
      {proposals.length ? (
        <ul className="learning-rows">
          {proposals.map((proposal) => (
            <li className="learning-row" key={proposal.id}>
              <div className="learning-row-body">
                <p className="learning-row-text">{proposal.skill}</p>
                <p className="learning-row-note">{proposal.rationale}</p>
                <p className="learning-row-note">
                  {proposal.status === "proposed"
                    ? "Awaiting review"
                    : proposal.status === "acknowledged"
                      ? "Acknowledged"
                      : proposal.status === "dismissed"
                        ? "Dismissed"
                        : proposal.status}{" "}
                  · Not evaluated
                </p>
              </div>
              <div className="learning-row-actions">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => onSelect(proposal.id)}
                >
                  View details
                </Button>
              </div>
            </li>
          ))}
        </ul>
      ) : (
        <p className="learning-empty">No skill proposals yet.</p>
      )}
      {skipped.length ? (
        <p className="learning-row-note">
          {skipped.length} observation{skipped.length === 1 ? " was" : "s were"}{" "}
          not evaluated.
        </p>
      ) : null}
      {selectedId && !current ? (
        <p role="alert">This skill proposal is no longer available.</p>
      ) : null}
      <Sheet
        open={Boolean(current)}
        onOpenChange={(value) => {
          if (!value) onSelect(null);
        }}
      >
        <SheetContent className="left-2 w-auto max-w-none sm:left-auto sm:w-xl">
          {current ? (
            <>
              <SheetHeader className="flex-none">
                <SheetTitle>{current.skill} proposal</SheetTitle>
                <SheetDescription>
                  Read-only log. Viewing this proposal does not change any file.
                </SheetDescription>
              </SheetHeader>
              <ScrollArea
                className="min-h-0 flex-1"
                viewportProps={{
                  "aria-label": "Proposal details",
                  role: "region",
                }}
              >
                <div className="skill-review-body">
                  <section>
                    <h3>Rationale</h3>
                    <p>{current.rationale}</p>
                  </section>
                  <section>
                    <h3>Evidence</h3>
                    {current.observations.length ? (
                      <ul>
                        {current.observations.map((observation) => (
                          <li key={observation.id}>
                            <p>{observation.content}</p>
                            {evidenceSource(observation) ? (
                              <p className="learning-row-note">
                                {evidenceSource(observation)}
                              </p>
                            ) : null}
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <p>No evidence available.</p>
                    )}
                  </section>
                  <section>
                    <h3>Evaluation</h3>
                    <p>Not evaluated</p>
                  </section>
                  <section>
                    <h3>Proposed diff</h3>
                    <p className="learning-row-note">
                      Base version: {current.baseHash.slice(0, 12)}
                    </p>
                    <pre className="skill-review-diff">{current.diff}</pre>
                  </section>
                </div>
              </ScrollArea>
            </>
          ) : null}
        </SheetContent>
      </Sheet>
    </section>
  );
}
