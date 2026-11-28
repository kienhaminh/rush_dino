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
      <section className="flex flex-col gap-1">
        <BrainHeading level={3} title={title} count={list.length} />
        <ul className="flex flex-col gap-1">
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
                <span className="flex text-icon" aria-hidden="true">
                  <Zap className="size-4" />
                </span>
                <span className="brain-row-text">
                  <span className="font-mono text-xs">{skill.name}</span>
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
        <p className="max-w-[640px] text-muted-foreground">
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
      <div className="flex min-h-7 flex-wrap items-center gap-2 pr-8">
        <span className="brain-kind">
          <Zap aria-hidden="true" />
          {skill.isBuiltIn ? "Built-in skill" : "Your skill"}
        </span>
        {skill.enabled ? null : <Badge variant="secondary">Turned off</Badge>}
      </div>
      <p className="font-mono text-lg font-medium break-words">{skill.name}</p>
      {skill.description ? (
        <p className="text-muted-foreground">{skill.description}</p>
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
                <span className="flex flex-wrap gap-1">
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
              value: <span className="font-mono text-xs">{skill.path}</span>,
            },
          ]}
        />
      </section>
      <section className="brain-sub">
        <BrainHeading level={3} title="Instructions" />
        {skill.instructions.trim() ? (
          <pre className="max-h-[60dvh] overflow-auto rounded-lg bg-surface-sunken p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words">
            {skill.instructions}
          </pre>
        ) : (
          <BrainEmptyNote>No instructions.</BrainEmptyNote>
        )}
      </section>
    </>
  );
}
