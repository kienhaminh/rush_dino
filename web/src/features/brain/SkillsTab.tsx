import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Zap } from "lucide-react";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { brainKeys, skillsApi, type SkillRecord } from "./api";
import { groupSkills } from "./brain-model";
import {
  BrainEmptyNote,
  BrainFacts,
  BrainHeading,
  BrainSplit,
} from "./BrainLayout";

/** What the bots know how to do; view only. */
export function SkillsTab({ query }: { query: string }) {
  const skills = useQuery({
    queryKey: brainKeys.skills,
    queryFn: ({ signal }) => skillsApi.list(signal),
  });
  const [picked, setPicked] = useState<string | null>(null);
  const items = skills.data?.items ?? [];
  const { yours, builtIn } = groupSkills(items, query);
  const selected = items.find((skill) => skill.name === picked) ?? null;
  const group = (title: string, list: SkillRecord[]) =>
    list.length > 0 ? (
      <section className="brain-group">
        <BrainHeading level={3} title={title} count={list.length} />
        <ul className="brain-rows">
          {list.map((skill) => (
            <li key={skill.name}>
              <button
                type="button"
                className="brain-row"
                data-layout="skill"
                aria-current={
                  skill.name === selected?.name ? "true" : undefined
                }
                onClick={() => setPicked(skill.name)}
              >
                <span className="brain-row-icon" aria-hidden="true">
                  <Zap />
                </span>
                <span className="brain-row-text">
                  <span className="brain-mono">{skill.name}</span>
                  {skill.enabled ? null : (
                    <Badge variant="secondary">Turned off</Badge>
                  )}
                </span>
                <span className="brain-row-meta">{skill.description}</span>
              </button>
            </li>
          ))}
        </ul>
      </section>
    ) : null;

  return (
    <AsyncContent
      pending={skills.isPending}
      error={skills.error}
      retry={skills.refetch}
      pendingTitle="Loading skills…"
      errorTitle="Unable to load skills"
    >
      <BrainSplit
        label="Skills"
        inspectorLabel="Skill details"
        onClose={() => setPicked(null)}
        inspector={selected ? <SkillInspector skill={selected} /> : null}
      >
        <p className="brain-lede">
          A skill teaches the bots one kind of work. Ask Main to add or change
          one.
        </p>
        {group("Yours", yours)}
        {group("Built-in", builtIn)}
        {yours.length + builtIn.length === 0 ? (
          query ? (
            <BrainEmptyNote>No skills match “{query}”.</BrainEmptyNote>
          ) : (
            <EmptyState
              title="No skills yet"
              description="A skill teaches Dino and the team how to do one kind of work."
            />
          )
        ) : null}
      </BrainSplit>
    </AsyncContent>
  );
}

function SkillInspector({ skill }: { skill: SkillRecord }) {
  return (
    <>
      <div className="brain-inspector-head">
        <span className="brain-kind">
          <Zap aria-hidden="true" />
          {skill.isBuiltIn ? "Built-in skill" : "Your skill"}
        </span>
        {skill.enabled ? null : <Badge variant="secondary">Turned off</Badge>}
      </div>
      <p className="brain-quote brain-mono">{skill.name}</p>
      {skill.description ? (
        <p className="brain-body">{skill.description}</p>
      ) : null}
      <section className="brain-sub">
        <BrainHeading level={3} title="Details" />
        <BrainFacts
          items={[
            {
              label: "Used by",
              value: skill.usedBy.length
                ? skill.usedBy.map((user) => user.name).join(", ")
                : "Dino only",
            },
            {
              label: "Tools",
              value: skill.tools.length ? (
                <span className="brain-tags">
                  {skill.tools.map((tool) => (
                    <Badge key={tool} variant="outline">
                      {tool}
                    </Badge>
                  ))}
                </span>
              ) : (
                "Any"
              ),
            },
            {
              label: "Path",
              value: <span className="brain-mono">{skill.path}</span>,
            },
          ]}
        />
      </section>
      <section className="brain-sub">
        <BrainHeading level={3} title="Instructions" />
        {skill.instructions.trim() ? (
          <pre className="brain-file">{skill.instructions}</pre>
        ) : (
          <BrainEmptyNote>No instructions.</BrainEmptyNote>
        )}
      </section>
    </>
  );
}
