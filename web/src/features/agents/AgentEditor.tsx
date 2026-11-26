import { useId, useMemo, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Sparkles } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { agentsApi, agentKeys, oversightLabel } from "./api";
import type { Agent, BotAvatarSpec, OversightLevel } from "./api";
import { AvatarStudioPicker } from "./AvatarStudioPicker";
import { resolveBotAvatar } from "./botAvatarData";
import {
  BLUEPRINT_CATEGORIES,
  JOB_BLUEPRINTS,
  type BlueprintCadence,
  type JobBlueprint,
} from "./jobBlueprints";

const selectClassName =
  "h-8 w-full rounded-md border border-input bg-transparent px-2.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50";

const OVERSIGHT_HINTS: Record<OversightLevel, string> = {
  hand_over:
    "Can run repeatable, easily reversible jobs alone and summarize outcomes.",
  review:
    "Drafts work and prepares outputs, pausing for you before external sends or edits.",
  approve:
    "Asks your confirmation before non-plain shell commands or irreversible actions.",
};

const CADENCE_LABELS: Record<BlueprintCadence, string> = {
  one_off: "One-off",
  recurring: "Recurring",
  monitoring: "Monitoring",
};

export function AgentEditor({
  agent,
  onClose,
}: {
  agent?: Agent;
  onClose: () => void;
}) {
  const isEditing = Boolean(agent);
  const isMain = agent?.id === "main";
  const formId = useId();
  const client = useQueryClient();
  const navigate = useNavigate();
  const [nameError, setNameError] = useState<string | null>(null);
  const [showBlueprints, setShowBlueprints] = useState(false);
  const [blueprintCategory, setBlueprintCategory] = useState<string>("All");
  const [blueprintQuery, setBlueprintQuery] = useState("");
  const [formRevision, setFormRevision] = useState(0);
  const [oversightHint, setOversightHint] = useState<OversightLevel>(
    (agent?.oversight as OversightLevel) ?? "review",
  );
  const [draftDefaults, setDraftDefaults] = useState<{
    name: string;
    description: string;
    rules: string;
    systemPrompt: string;
    owns: string;
    antiJobs: string;
    oversight: OversightLevel;
    modelTier: string;
    model: string;
    effort: string;
    proofRequirements: string;
    temperament: string;
    skills: string;
  }>(() => ({
    name: agent?.name ?? "",
    description: agent?.description ?? "",
    rules: agent?.rules ?? "",
    systemPrompt: agent?.systemPrompt ?? "",
    owns: agent?.owns ?? "",
    antiJobs: agent?.antiJobs ?? "",
    oversight: (agent?.oversight as OversightLevel) ?? "review",
    modelTier: agent?.modelTier ?? "",
    model: agent?.model ?? "",
    effort: agent?.effort ?? "",
    proofRequirements: agent?.proofRequirements ?? "",
    temperament: agent?.temperament ?? "",
    skills: agent?.skills ?? "",
  }));
  const [avatar, setAvatar] = useState<BotAvatarSpec>(() => {
    const resolved = resolveBotAvatar(agent?.id ?? "new-bot", agent?.avatar);
    return {
      shape: resolved.shape,
      expression: resolved.expression,
      color: resolved.color.id,
    };
  });

  const filteredBlueprints = useMemo(() => {
    const q = blueprintQuery.trim().toLowerCase();
    return JOB_BLUEPRINTS.filter((bp) => {
      if (blueprintCategory === "Starters" && !bp.starter) return false;
      if (
        blueprintCategory !== "All" &&
        blueprintCategory !== "Starters" &&
        bp.category !== blueprintCategory
      ) {
        return false;
      }
      if (!q) return true;
      return (
        bp.name.toLowerCase().includes(q) ||
        bp.category.toLowerCase().includes(q) ||
        bp.description.toLowerCase().includes(q)
      );
    });
  }, [blueprintCategory, blueprintQuery]);

  const applyBlueprint = (bp: JobBlueprint) => {
    setDraftDefaults({
      name: bp.name,
      description: bp.description,
      rules: bp.rules,
      systemPrompt: bp.systemPrompt,
      owns: bp.owns,
      antiJobs: bp.antiJobs,
      oversight: bp.oversight,
      modelTier: bp.modelTier ?? "",
      model: "",
      effort: bp.effort ?? "",
      proofRequirements: bp.proofRequirements,
      temperament: bp.temperament,
      skills: "",
    });
    setOversightHint(bp.oversight);
    setAvatar(bp.avatar);
    setNameError(null);
    setShowBlueprints(false);
    setFormRevision((r) => r + 1);
  };

  const mutation = useMutation({
    mutationFn: (form: FormData) => {
      const oversightRaw = String(form.get("oversight") ?? "review").trim();
      const modelRaw = form.get("model");
      const modelValue =
        typeof modelRaw === "string" ? modelRaw.trim() : undefined;
      const modelTierRaw = String(form.get("modelTier") ?? "").trim();
      const effortRaw = form.get("effort");
      const effortValue =
        typeof effortRaw === "string" ? effortRaw.trim() : undefined;
      const displayNameRaw = String(form.get("displayName") ?? "").trim();
      const rulesRaw = String(form.get("rules") ?? "").trim();
      const ownsRaw = String(form.get("owns") ?? "").trim();
      const antiJobsRaw = String(form.get("antiJobs") ?? "").trim();
      const proofRaw = String(form.get("proofRequirements") ?? "").trim();
      const temperamentRaw = String(form.get("temperament") ?? "").trim();
      const skillsRaw = String(form.get("skills") ?? "").trim();
      const rawName = String(form.get("name") ?? "").trim();
      return agentsApi.create({
        name: agent ? agent.id : rawName,
        displayName: agent
          ? displayNameRaw || undefined
          : rawName || undefined,
        description: String(form.get("description") ?? "").trim(),
        systemPrompt: String(form.get("systemPrompt") ?? "").trim(),
        rules: rulesRaw,
        skills: skillsRaw || undefined,
        avatar: isMain ? undefined : avatar,
        owns: isEditing ? ownsRaw : ownsRaw || undefined,
        antiJobs: isEditing ? antiJobsRaw : antiJobsRaw || undefined,
        oversight: isMain
          ? undefined
          : ((oversightRaw || "review") as OversightLevel),
        proofRequirements: isEditing ? proofRaw : proofRaw || undefined,
        model: isMain
          ? undefined
          : isEditing
            ? modelValue
            : modelValue || undefined,
        modelTier: isEditing ? modelTierRaw : modelTierRaw || undefined,
        effort: effortValue,
        temperament: !isEditing && temperamentRaw ? temperamentRaw : undefined,
        create: !isEditing,
      });
    },
    onSuccess: async (saved) => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
      if (isMain) {
        await client.invalidateQueries({ queryKey: agentKeys.main });
      }
      onClose();
      if (!isEditing) {
        navigate(`/chat/${encodeURIComponent(saved.id)}`);
      }
    },
  });
  return (
    <Modal
      title={isEditing ? `Edit ${agent?.name}` : "New bot"}
      busy={mutation.isPending}
      onClose={onClose}
      footer={
        <div className="flex flex-wrap justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={mutation.isPending}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button type="submit" form={formId} disabled={mutation.isPending}>
            {mutation.isPending
              ? isEditing
                ? "Saving…"
                : "Creating…"
              : isEditing
                ? "Save changes"
                : "Create bot"}
          </Button>
        </div>
      }
    >
      <form
        key={formRevision}
        id={formId}
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          const form = new FormData(event.currentTarget);
          if (!isEditing) {
            const name = String(form.get("name") ?? "").trim();
            if (!name) {
              setNameError("Bot name is required.");
              const nameInput = event.currentTarget.elements.namedItem("name");
              if (nameInput instanceof HTMLInputElement) nameInput.focus();
              return;
            }
          }
          setNameError(null);
          mutation.mutate(form);
        }}
      >
        {!isEditing ? (
          <div className="flex flex-col gap-2">
            <div className="flex items-center justify-between">
              <span className="text-xs font-medium text-muted-foreground">
                Quick start
              </span>
              <Button
                type="button"
                size="xs"
                variant="outline"
                onClick={() => setShowBlueprints((open) => !open)}
              >
                <Sparkles className="size-3.5" />
                {showBlueprints ? "Hide templates" : "Start from a template"}
              </Button>
            </div>
            {showBlueprints ? (
              <div className="flex flex-col gap-2 rounded-lg border border-border bg-muted/20 p-2.5">
                <Input
                  value={blueprintQuery}
                  onChange={(e) => setBlueprintQuery(e.target.value)}
                  placeholder="Search templates across 9 categories…"
                  aria-label="Search job templates"
                />
                <div className="flex flex-wrap gap-1">
                  {(["All", "Starters", ...BLUEPRINT_CATEGORIES] as const).map(
                    (cat) => (
                      <Button
                        key={cat}
                        type="button"
                        size="xs"
                        variant={
                          blueprintCategory === cat ? "default" : "ghost"
                        }
                        onClick={() => setBlueprintCategory(cat)}
                      >
                        {cat}
                      </Button>
                    ),
                  )}
                </div>
                <div
                  className="grid max-h-60 gap-2 overflow-y-auto sm:grid-cols-2"
                  aria-label="Job templates"
                >
                  {filteredBlueprints.map((bp) => (
                    <button
                      key={bp.id}
                      type="button"
                      onClick={() => applyBlueprint(bp)}
                      className="flex flex-col gap-1 rounded-lg border border-border bg-card p-2.5 text-left transition-colors hover:bg-muted"
                    >
                      <span className="flex items-center justify-between gap-2 text-xs font-medium text-foreground">
                        <span className="truncate">{bp.name}</span>
                        <span className="shrink-0 text-xs text-muted-foreground">
                          {bp.category}
                        </span>
                      </span>
                      <span className="line-clamp-2 text-xs text-muted-foreground">
                        {bp.description}
                      </span>
                      <span className="mt-0.5 flex flex-wrap gap-1">
                        <Badge variant="outline">
                          {CADENCE_LABELS[bp.bestAs]}
                        </Badge>
                        <Badge variant="secondary">
                          {oversightLabel(bp.oversight)}
                        </Badge>
                      </span>
                    </button>
                  ))}
                  {filteredBlueprints.length === 0 ? (
                    <p className="col-span-full py-3 text-center text-xs text-muted-foreground">
                      No matching job templates.
                    </p>
                  ) : null}
                </div>
              </div>
            ) : null}
          </div>
        ) : null}
        {!isMain ? (
          <AvatarStudioPicker
            botId={agent?.id ?? (draftDefaults.name || "new-bot")}
            value={avatar}
            onChange={setAvatar}
          />
        ) : null}
        <FieldGroup spacing="comfortable">
          {!isEditing ? (
            <Field>
              <FieldLabel htmlFor="agent-name">Bot name</FieldLabel>
              <Input
                id="agent-name"
                name="name"
                required
                placeholder="Projects Manager"
                defaultValue={draftDefaults.name}
                autoFocus
                aria-invalid={nameError ? true : undefined}
                aria-describedby={
                  nameError
                    ? "agent-name-help agent-name-error"
                    : "agent-name-help"
                }
                onChange={(event) => {
                  if (event.currentTarget.value.trim()) {
                    setNameError(null);
                  }
                }}
              />
              <FieldDescription id="agent-name-help">
                Any name works; RushDino generates a stable ID automatically.
              </FieldDescription>
              {nameError ? (
                <p
                  className="text-xs text-destructive"
                  id="agent-name-error"
                  role="alert"
                >
                  {nameError}
                </p>
              ) : null}
            </Field>
          ) : (
            <Field>
              <FieldLabel htmlFor="agent-display-name">Bot name</FieldLabel>
              <Input
                id="agent-display-name"
                name="displayName"
                defaultValue={draftDefaults.name}
                autoFocus
              />
            </Field>
          )}
          <Field>
            <FieldLabel htmlFor="agent-description">
              Description (optional)
            </FieldLabel>
            <Input
              id="agent-description"
              name="description"
              placeholder="Short summary of what this bot helps with"
              defaultValue={draftDefaults.description}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-rules">
              Rules &amp; permissions (optional)
            </FieldLabel>
            <Textarea
              id="agent-rules"
              name="rules"
              rows={3}
              placeholder="Declare rules, delegation agreements, and boundaries for this bot"
              defaultValue={draftDefaults.rules}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-instructions">
              Instructions (optional)
            </FieldLabel>
            <Textarea
              id="agent-instructions"
              name="systemPrompt"
              rows={3}
              placeholder="Leave blank to generate default instructions from the bot name and role"
              defaultValue={draftDefaults.systemPrompt}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-owns">Owns</FieldLabel>
            <Input
              id="agent-owns"
              name="owns"
              placeholder="Scoped deliverables and definition of done"
              defaultValue={draftDefaults.owns}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-anti-jobs">Anti-jobs</FieldLabel>
            <Input
              id="agent-anti-jobs"
              name="antiJobs"
              placeholder="Actions prohibited without explicit approval"
              defaultValue={draftDefaults.antiJobs}
            />
          </Field>
          <div className={isMain ? "grid gap-3" : "grid gap-3 sm:grid-cols-2"}>
            {!isMain ? (
              <Field>
                <FieldLabel htmlFor="agent-oversight">Oversight</FieldLabel>
                <select
                  id="agent-oversight"
                  name="oversight"
                  className={selectClassName}
                  defaultValue={draftDefaults.oversight}
                  onChange={(e) =>
                    setOversightHint(e.target.value as OversightLevel)
                  }
                >
                  <option value="hand_over">Hand over (autonomous)</option>
                  <option value="review">Review (default)</option>
                  <option value="approve">Approve (strict confirmation)</option>
                </select>
                <FieldDescription>
                  {OVERSIGHT_HINTS[oversightHint]}
                </FieldDescription>
              </Field>
            ) : null}
            <Field>
              <FieldLabel htmlFor="agent-model-tier">Model tier</FieldLabel>
              <select
                id="agent-model-tier"
                name="modelTier"
                className={selectClassName}
                defaultValue={draftDefaults.modelTier}
              >
                <option value="">Default (gpt-6.2-sol)</option>
                <option value="fast">Fast</option>
                <option value="balanced">Balanced</option>
                <option value="deep">Deep</option>
              </select>
            </Field>
          </div>
          {!isMain ? (
            <div className="grid gap-3 sm:grid-cols-2">
              <Field>
                <FieldLabel htmlFor="agent-model">Model (optional)</FieldLabel>
                <Input
                  id="agent-model"
                  name="model"
                  placeholder="Auto (gpt-6.2-sol)"
                  defaultValue={draftDefaults.model}
                />
              </Field>
              <Field>
                <FieldLabel htmlFor="agent-effort">Reasoning effort</FieldLabel>
                <select
                  id="agent-effort"
                  name="effort"
                  className={selectClassName}
                  defaultValue={draftDefaults.effort}
                >
                  <option value="">Default</option>
                  <option value="off">Off</option>
                  <option value="minimal">Minimal</option>
                  <option value="low">Low</option>
                  <option value="medium">Medium</option>
                  <option value="high">High</option>
                  <option value="xhigh">Extra high</option>
                  <option value="max">Max</option>
                  <option value="adaptive">Adaptive</option>
                </select>
              </Field>
            </div>
          ) : (
            <Field>
              <FieldLabel htmlFor="agent-effort">Reasoning effort</FieldLabel>
              <select
                id="agent-effort"
                name="effort"
                className={selectClassName}
                defaultValue={draftDefaults.effort}
              >
                <option value="">Default</option>
                <option value="off">Off</option>
                <option value="minimal">Minimal</option>
                <option value="low">Low</option>
                <option value="medium">Medium</option>
                <option value="high">High</option>
                <option value="xhigh">Extra high</option>
                <option value="max">Max</option>
                <option value="adaptive">Adaptive</option>
              </select>
            </Field>
          )}
          <Field>
            <FieldLabel htmlFor="agent-proof">Proof requirements</FieldLabel>
            <Input
              id="agent-proof"
              name="proofRequirements"
              placeholder="Required verification before reporting done"
              defaultValue={draftDefaults.proofRequirements}
            />
          </Field>
          {!isMain ? (
            <Field>
              <FieldLabel htmlFor="agent-skills">
                Skills (optional, comma-separated)
              </FieldLabel>
              <Input
                id="agent-skills"
                name="skills"
                placeholder="agent-cli, team-coordination"
                defaultValue={draftDefaults.skills}
              />
            </Field>
          ) : null}
          {!isEditing ? (
            <Field>
              <FieldLabel htmlFor="agent-temperament">
                Temperament (optional)
              </FieldLabel>
              <Input
                id="agent-temperament"
                name="temperament"
                placeholder="curious, diligent"
                defaultValue={draftDefaults.temperament}
              />
            </Field>
          ) : null}
          {!isMain ? (
            <p className="text-xs text-muted-foreground">
              Peer bots share this local workspace and credentials. Separate
              bots organize roles, not security isolation.
            </p>
          ) : null}
        </FieldGroup>
        <ErrorNotice error={mutation.error} />
      </form>
    </Modal>
  );
}
