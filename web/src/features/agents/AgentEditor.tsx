import { useId, useMemo, useState } from "react";
import { FormSelect } from "./FormSelect";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Sparkles } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Modal } from "@/components/Modal";
import { ErrorNotice } from "@/components/AsyncContent";
import { agentsApi, agentKeys } from "./api";
import type { Agent, BotAvatarSpec } from "./api";
import { AvatarStudioPicker } from "./AvatarStudioPicker";
import { resolveBotAvatar } from "./botAvatarData";
import { spaceKeys, spacesApi } from "@/features/spaces/api";
import {
  BLUEPRINT_CATEGORIES,
  JOB_BLUEPRINTS,
  type BlueprintCadence,
  type JobBlueprint,
} from "./jobBlueprints";

const effortOptions = [
  { value: "", label: "Default" },
  { value: "off", label: "Off" },
  { value: "minimal", label: "Minimal" },
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
  { value: "xhigh", label: "Extra high" },
  { value: "max", label: "Max" },
  { value: "adaptive", label: "Adaptive" },
];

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
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [draftDefaults, setDraftDefaults] = useState<{
    name: string;
    description: string;
    rules: string;
    systemPrompt: string;
    modelTier: string;
    model: string;
    effort: string;
    temperament: string;
    skills: string;
  }>(() => ({
    name: agent?.name ?? "",
    description: agent?.description ?? "",
    rules: agent?.rules ?? "",
    systemPrompt: agent?.systemPrompt ?? "",
    modelTier: agent?.modelTier ?? "",
    model: agent?.model ?? "",
    effort: agent?.effort ?? "",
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
  const [spaceId, setSpaceId] = useState(agent?.spaceId ?? "");
  const [spaceLead, setSpaceLead] = useState(Boolean(agent?.spaceLead));

  const spacesQuery = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
    enabled: !isMain,
    retry: false,
  });
  const installedSpaces = useMemo(
    () => (Array.isArray(spacesQuery.data) ? spacesQuery.data : []),
    [spacesQuery.data],
  );
  const spaceOptions = useMemo(() => {
    const options = [{ value: "", label: "None" }];
    for (const space of installedSpaces) {
      const label = space.id.charAt(0).toUpperCase() + space.id.slice(1);
      options.push({ value: space.id, label });
    }
    if (spaceId && !installedSpaces.some((space) => space.id === spaceId)) {
      const label = spaceId.charAt(0).toUpperCase() + spaceId.slice(1);
      options.push({ value: spaceId, label });
    }
    return options;
  }, [installedSpaces, spaceId]);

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
      modelTier: bp.modelTier ?? "",
      model: "",
      effort: bp.effort ?? "",
      temperament: bp.temperament,
      skills: "",
    });
    setAvatar(bp.avatar);
    setNameError(null);
    setShowBlueprints(false);
    setFormRevision((r) => r + 1);
  };

  const mutation = useMutation({
    mutationFn: (form: FormData) => {
      const modelRaw = form.get("model");
      const modelValue =
        typeof modelRaw === "string" ? modelRaw.trim() : undefined;
      const modelTierRaw = String(form.get("modelTier") ?? "").trim();
      const effortRaw = form.get("effort");
      const effortValue =
        typeof effortRaw === "string" ? effortRaw.trim() : undefined;
      const displayNameRaw = String(form.get("displayName") ?? "").trim();
      const rulesRaw = String(form.get("rules") ?? "").trim();
      const temperamentRaw = String(form.get("temperament") ?? "").trim();
      const skillsRaw = String(form.get("skills") ?? "").trim();
      const rawName = String(form.get("name") ?? "").trim();
      return agentsApi.create({
        name: agent ? agent.id : rawName,
        displayName: agent ? displayNameRaw || undefined : rawName || undefined,
        description: String(form.get("description") ?? "").trim(),
        systemPrompt: String(form.get("systemPrompt") ?? "").trim(),
        rules: rulesRaw,
        skills: skillsRaw || undefined,
        avatar: isMain ? undefined : avatar,
        model: isMain
          ? undefined
          : isEditing
            ? modelValue
            : modelValue || undefined,
        modelTier: isEditing ? modelTierRaw : modelTierRaw || undefined,
        effort: effortValue,
        temperament: !isEditing && temperamentRaw ? temperamentRaw : undefined,
        spaceId: isMain ? undefined : isEditing ? spaceId : spaceId || undefined,
        spaceLead: isMain ? undefined : Boolean(spaceId) && spaceLead,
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
  const deleteMutation = useMutation({
    mutationFn: () => agentsApi.delete(agent!.id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
      onClose();
      navigate("/chat");
    },
  });
  const busy = mutation.isPending || deleteMutation.isPending;
  return (
    <Modal
      title={isEditing ? `Edit ${agent?.name}` : "New bot"}
      busy={busy}
      onClose={onClose}
      footer={
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            {isEditing && !isMain && !agent?.spaceOwner ? (
              confirmDelete ? (
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    type="button"
                    variant="destructive"
                    size="sm"
                    disabled={busy}
                    onClick={() => deleteMutation.mutate()}
                  >
                    {deleteMutation.isPending ? "Deleting…" : "Confirm delete"}
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    disabled={busy}
                    onClick={() => setConfirmDelete(false)}
                  >
                    Keep
                  </Button>
                </div>
              ) : (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={busy}
                  onClick={() => setConfirmDelete(true)}
                >
                  Delete bot
                </Button>
              )
            ) : null}
          </div>
          <div className="flex flex-wrap justify-end gap-2">
            <Button
              type="button"
              variant="outline"
              disabled={busy}
              onClick={onClose}
            >
              Cancel
            </Button>
            <Button type="submit" form={formId} disabled={busy}>
              {mutation.isPending
                ? isEditing
                  ? "Saving…"
                  : "Creating…"
                : isEditing
                  ? "Save changes"
                  : "Create bot"}
            </Button>
          </div>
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
              <div className="flex flex-col gap-2 rounded-xl bg-item p-3">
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
                          blueprintCategory === cat ? "secondary" : "ghost"
                        }
                        aria-pressed={blueprintCategory === cat}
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
                      className="flex flex-col gap-1 rounded-lg bg-background p-3 text-left transition-colors hover:bg-muted"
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
              Rules (optional)
            </FieldLabel>
            <Textarea
              id="agent-rules"
              name="rules"
              rows={3}
              placeholder="Working principles and conventions (the bot can also update these itself)"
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
            <FieldLabel htmlFor="agent-model-tier">Model tier</FieldLabel>
            <FormSelect
              id="agent-model-tier"
              name="modelTier"
              options={[
                { value: "", label: "Default (gpt-6.2-sol)" },
                { value: "fast", label: "Fast" },
                { value: "balanced", label: "Balanced" },
                { value: "deep", label: "Deep" },
              ]}
              defaultValue={draftDefaults.modelTier}
            />
          </Field>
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
                <FormSelect
                  id="agent-effort"
                  name="effort"
                  options={effortOptions}
                  defaultValue={draftDefaults.effort}
                />
              </Field>
            </div>
          ) : (
            <Field>
              <FieldLabel htmlFor="agent-effort">Reasoning effort</FieldLabel>
              <FormSelect
                id="agent-effort"
                name="effort"
                options={effortOptions}
                defaultValue={draftDefaults.effort}
              />
            </Field>
          )}
          {!isMain && spaceOptions.length > 1 ? (
            <div className="flex flex-col gap-2">
              <Field>
                <FieldLabel htmlFor="agent-space">Space (optional)</FieldLabel>
                <FormSelect
                  id="agent-space"
                  options={spaceOptions}
                  value={spaceId}
                  onValueChange={(next) => {
                    setSpaceId(next);
                    if (!next) setSpaceLead(false);
                  }}
                />
              </Field>
              {spaceId ? (
                <label className="flex cursor-pointer items-center gap-2 text-sm text-foreground">
                  <Checkbox
                    id="agent-space-lead"
                    checked={spaceLead}
                    onCheckedChange={(checked) =>
                      setSpaceLead(Boolean(checked))
                    }
                  />
                  <span>Space Lead</span>
                </label>
              ) : null}
            </div>
          ) : null}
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
              Peer bots share this local workspace and environment boundary, and
              manage their own working rules and notes autonomously.
            </p>
          ) : null}
        </FieldGroup>
        <ErrorNotice error={mutation.error ?? deleteMutation.error} />
      </form>
    </Modal>
  );
}
