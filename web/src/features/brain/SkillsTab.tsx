import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, Sparkles, Trash2 } from "lucide-react";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "@/components/AsyncContent";
import { Modal } from "@/components/Modal";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Textarea } from "@/components/ui/textarea";
import { brainKeys, skillsApi, type SkillRecord } from "./api";
import { groupSkills, validSkillName } from "./brain-model";
import {
  BrainConfirm,
  BrainCrumb,
  BrainGroupLabel,
  BrainList,
  BrainRow,
} from "./BrainList";

function matches(skill: SkillRecord, query: string) {
  const needle = query.trim().toLowerCase();
  return (
    !needle ||
    skill.name.toLowerCase().includes(needle) ||
    skill.description.toLowerCase().includes(needle)
  );
}

export function SkillsTab() {
  const skills = useQuery({
    queryKey: brainKeys.skills,
    queryFn: ({ signal }) => skillsApi.list(signal),
  });
  const [query, setQuery] = useState("");
  const [picked, setPicked] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const items = skills.data?.items ?? [];
  const { yours, builtIn } = groupSkills(items);
  const ordered = [...yours, ...builtIn];
  const selected =
    ordered.find((skill) => skill.name === picked) ?? ordered[0] ?? null;
  const row = (skill: SkillRecord) => (
    <BrainRow
      key={skill.name}
      selected={skill.name === selected?.name}
      onSelect={() => setPicked(skill.name)}
      icon={<Sparkles className="size-4" />}
    >
      <span className="brain-mono">{skill.name}</span>
    </BrainRow>
  );
  const visibleYours = yours.filter((skill) => matches(skill, query));
  const visibleBuiltIn = builtIn.filter((skill) => matches(skill, query));

  return (
    <AsyncContent
      pending={skills.isPending}
      error={skills.error}
      retry={skills.refetch}
      pendingTitle="Loading skills…"
      errorTitle="Unable to load skills"
    >
      <div className="brain">
        <BrainList
          label="Skills"
          placeholder="Find a skill"
          query={query}
          onQuery={setQuery}
        >
          <BrainGroupLabel
            count={yours.length}
            action={
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                aria-label="New skill"
                onClick={() => setCreating(true)}
              >
                <Plus />
              </Button>
            }
          >
            Yours
          </BrainGroupLabel>
          {visibleYours.map(row)}
          {yours.length === 0 ? (
            <p className="brain-list-note">No skills of your own yet.</p>
          ) : null}
          <BrainGroupLabel count={builtIn.length}>Built-in</BrainGroupLabel>
          {visibleBuiltIn.map(row)}
          {query && visibleYours.length + visibleBuiltIn.length === 0 ? (
            <p className="brain-list-note">No skills match.</p>
          ) : null}
        </BrainList>
        {selected ? (
          <SkillEditor
            key={selected.name}
            skill={selected}
            onDeleted={() => setPicked(null)}
          />
        ) : (
          <div className="brain-empty">
            <EmptyState
              title="No skills yet"
              description="A skill teaches Dino and the team how to do one kind of work."
            />
          </div>
        )}
      </div>
      {creating ? (
        <NewSkill
          taken={items.map((skill) => skill.name)}
          onClose={() => setCreating(false)}
          onCreated={(name) => {
            setCreating(false);
            setPicked(name);
          }}
        />
      ) : null}
    </AsyncContent>
  );
}

function SkillEditor({
  skill,
  onDeleted,
}: {
  skill: SkillRecord;
  onDeleted: () => void;
}) {
  const client = useQueryClient();
  const descriptionId = useId();
  const toolsId = useId();
  const [description, setDescription] = useState(skill.description);
  const [toolsText, setToolsText] = useState(skill.tools.join(", "));
  const [instructions, setInstructions] = useState(skill.instructions);
  const [deleting, setDeleting] = useState(false);
  const editable = !skill.isBuiltIn;
  const parsedTools = toolsText
    .split(",")
    .map((item) => item.trim())
    .filter(Boolean);
  const dirty =
    description !== skill.description ||
    instructions !== skill.instructions ||
    parsedTools.join(",") !== skill.tools.join(",");
  const save = useMutation({
    mutationFn: () =>
      skillsApi.save({
        name: skill.name,
        description,
        instructions,
        tools: parsedTools,
      }),
    // The response omits who uses the skill; refetch the list.
    onSuccess: () => client.invalidateQueries({ queryKey: brainKeys.skills }),
  });
  const remove = useMutation({
    mutationFn: () => skillsApi.remove(skill.name),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: brainKeys.skills });
      onDeleted();
    },
  });
  const lines = instructions ? instructions.split("\n").length : 0;
  const group = skill.isBuiltIn ? "Built-in" : "Yours";

  return (
    <section className="brain-editor" aria-label={skill.name}>
      <div className="brain-editor-head">
        <BrainCrumb items={["Skills", group]} />
        <div className="brain-title-line">
          <h1 className="brain-title brain-mono">{skill.name}</h1>
          <Badge variant="outline">{group}</Badge>
          {skill.enabled ? null : <Badge variant="secondary">Turned off</Badge>}
          <div className="brain-actions">
            {editable ? (
              <Button
                type="button"
                variant="destructive"
                size="icon"
                aria-label={`Delete ${skill.name}`}
                disabled={save.isPending}
                onClick={() => {
                  remove.reset();
                  setDeleting(true);
                }}
              >
                <Trash2 />
              </Button>
            ) : null}
            <Button
              type="button"
              disabled={
                !editable || !dirty || !description.trim() || save.isPending
              }
              onClick={() => save.mutate()}
            >
              {save.isPending ? "Saving…" : "Save"}
            </Button>
          </div>
        </div>
        <div className="brain-props">
          <span className="brain-prop-key">Used by</span>
          <span className="brain-prop-value">
            {skill.usedBy.length ? (
              skill.usedBy.map((user) => (
                <Badge key={user.id} variant="outline">
                  {user.name}
                </Badge>
              ))
            ) : (
              <span className="brain-muted">Dino only</span>
            )}
          </span>
          <span className="brain-prop-key">Tools</span>
          <span className="brain-prop-value">
            {skill.tools.length ? (
              skill.tools.map((tool) => (
                <Badge key={tool} variant="outline">
                  <span className="brain-mono">{tool}</span>
                </Badge>
              ))
            ) : (
              <span className="brain-muted">Any</span>
            )}
          </span>
        </div>
      </div>
      <div className="brain-file-bar">
        <span className="brain-mono">SKILL.md</span>
        <span>
          · {lines} {lines === 1 ? "line" : "lines"}
        </span>
        {editable ? null : <span>· Read-only</span>}
      </div>
      <ScrollArea className="min-h-0 flex-1">
        <div className="brain-editor-body">
          <ErrorNotice error={save.error} />
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor={descriptionId}>Description</FieldLabel>
              <Input
                id={descriptionId}
                value={description}
                readOnly={!editable}
                disabled={save.isPending}
                onChange={(event) => setDescription(event.target.value)}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor={toolsId}>Tools</FieldLabel>
              <Input
                id={toolsId}
                value={toolsText}
                placeholder="bash, web_search"
                readOnly={!editable}
                disabled={save.isPending}
                onChange={(event) => setToolsText(event.target.value)}
              />
              <FieldDescription>
                Comma-separated tool names allowed when this skill runs (empty =
                any).
              </FieldDescription>
            </Field>
          </FieldGroup>
          <Textarea
            variant="code"
            aria-label={`Edit ${skill.name} instructions`}
            spellCheck={false}
            value={instructions}
            readOnly={!editable}
            disabled={save.isPending}
            onChange={(event) => setInstructions(event.target.value)}
          />
        </div>
      </ScrollArea>
      {deleting ? (
        <BrainConfirm
          title={`Delete ${skill.name}?`}
          description="Agents that list this skill lose it. This cannot be undone."
          action="Delete skill"
          busy={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate()}
          onClose={() => setDeleting(false)}
        />
      ) : null}
    </section>
  );
}

function NewSkill({
  taken,
  onClose,
  onCreated,
}: {
  taken: string[];
  onClose: () => void;
  onCreated: (name: string) => void;
}) {
  const formId = useId();
  const nameId = useId();
  const descriptionId = useId();
  const toolsId = useId();
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [toolsText, setToolsText] = useState("");
  const trimmed = name.trim();
  const clash = taken.includes(trimmed);
  const named = validSkillName(trimmed);
  const ready = named && !clash && description.trim() !== "";
  const create = useMutation({
    mutationFn: () =>
      skillsApi.save({
        name: trimmed,
        description: description.trim(),
        instructions: "",
        tools: toolsText
          .split(",")
          .map((item) => item.trim())
          .filter(Boolean),
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: brainKeys.skills });
      onCreated(trimmed);
    },
  });
  return (
    <Modal
      title="New skill"
      busy={create.isPending}
      onClose={onClose}
      footer={
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={create.isPending}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button
            type="submit"
            form={formId}
            disabled={!ready || create.isPending}
          >
            {create.isPending ? "Creating…" : "Create skill"}
          </Button>
        </div>
      }
    >
      <form
        id={formId}
        onSubmit={(event) => {
          event.preventDefault();
          if (ready) create.mutate();
        }}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor={nameId}>Name</FieldLabel>
            <Input
              id={nameId}
              placeholder="release-checklist"
              value={name}
              autoFocus
              aria-invalid={clash || (trimmed !== "" && !named) || undefined}
              onChange={(event) => setName(event.target.value)}
            />
            <FieldDescription>
              Lowercase letters, digits and single hyphens.
            </FieldDescription>
          </Field>
          <Field>
            <FieldLabel htmlFor={descriptionId}>Description</FieldLabel>
            <Input
              id={descriptionId}
              placeholder="When the skill applies, in one sentence"
              value={description}
              onChange={(event) => setDescription(event.target.value)}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor={toolsId}>Tools (optional)</FieldLabel>
            <Input
              id={toolsId}
              placeholder="bash, web_search"
              value={toolsText}
              onChange={(event) => setToolsText(event.target.value)}
            />
          </Field>
        </FieldGroup>
        {clash ? (
          <p className="brain-meta">A skill with this name already exists.</p>
        ) : null}
        <ErrorNotice error={create.error} />
      </form>
    </Modal>
  );
}
