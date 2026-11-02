import { useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Empty,
  EmptyHeader,
  EmptyTitle,
  EmptyDescription,
} from "@/components/ui/empty";
import { InputGroupButton } from "@/components/ui/input-group";
import {
  Command,
  CommandGroup,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from "@/components/ui/popover";
import { chatApi, chatKeys, type ChatSkill } from "./api";

export const maxSelectedSkills = 8;

type SkillPickerProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  selectedNames: string[];
  onSelectSkill: (skill: ChatSkill) => void;
  query: string;
  textareaRef: { current: HTMLTextAreaElement | null };
  composerRef: { current: HTMLDivElement | null };
  disabled?: boolean;
};

export function SkillPicker({
  open,
  onOpenChange,
  selectedNames,
  onSelectSkill,
  query,
  textareaRef,
  composerRef,
  disabled = false,
}: SkillPickerProps) {
  const [activeName, setActiveName] = useState("");
  const skillsQuery = useQuery({
    queryKey: chatKeys.skillCatalog,
    queryFn: ({ signal }) => chatApi.skills(signal),
    enabled: open,
    staleTime: 0,
    refetchOnMount: "always",
  });
  const skills = useMemo(() => {
    const terms = query.toLowerCase().trim().split(/\s+/).filter(Boolean);
    return (skillsQuery.data?.items ?? []).filter(
      (skill) =>
        skill.enabled &&
        terms.every((term) =>
          `${skill.name.replaceAll("-", " ")} ${skill.name} ${skill.description}`
            .toLowerCase()
            .includes(term),
        ),
    );
  }, [skillsQuery.data, query]);
  const choices = skills.filter(
    (skill) =>
      !selectedNames.includes(skill.name) &&
      selectedNames.length < maxSelectedSkills,
  );
  const active =
    choices.find((skill) => skill.name === activeName) ?? choices[0];

  // Keep typing and keyboard navigation in the composer, as with a slash command menu.
  useEffect(() => {
    const textarea = textareaRef.current;
    if (!open || !textarea) return;
    const keydown = (event: KeyboardEvent) => {
      if (
        event.isComposing ||
        !["ArrowDown", "ArrowUp", "Enter", "Escape"].includes(event.key)
      )
        return;
      if (event.key === "Enter" && event.shiftKey) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape") {
        onOpenChange(false);
      } else if (event.key === "Enter") {
        if (active && !skillsQuery.isFetching && !skillsQuery.isError)
          onSelectSkill(active);
      } else if (choices.length) {
        const index = choices.findIndex((skill) => skill.name === active?.name);
        const step = event.key === "ArrowDown" ? 1 : -1;
        const next = choices[(index + step + choices.length) % choices.length];
        if (next) setActiveName(next.name);
      }
    };
    textarea.addEventListener("keydown", keydown);
    const list = document.querySelector("[cmdk-list]");
    if (list?.id) textarea.setAttribute("aria-controls", list.id);
    const option =
      active &&
      document.querySelector(
        `[cmdk-item][data-value="${CSS.escape(active.name)}"]`,
      );
    if (option?.id) textarea.setAttribute("aria-activedescendant", option.id);
    return () => {
      textarea.removeEventListener("keydown", keydown);
      textarea.removeAttribute("aria-activedescendant");
      textarea.removeAttribute("aria-controls");
    };
  }, [
    open,
    textareaRef,
    active,
    choices,
    onOpenChange,
    onSelectSkill,
    skillsQuery.isFetching,
    skillsQuery.isError,
  ]);

  useEffect(() => {
    if (open && active)
      document
        .querySelector(`[cmdk-item][data-value="${CSS.escape(active.name)}"]`)
        ?.scrollIntoView({ block: "nearest" });
  }, [open, active]);

  return (
    <Popover
      open={open}
      onOpenChange={(nextOpen, details) => {
        const textarea = textareaRef.current;
        // The composer is the input for this popup, so returning to it stays inside.
        if (
          !nextOpen &&
          textarea &&
          ((details.reason === "focus-out" &&
            (details.event as FocusEvent).relatedTarget === textarea) ||
            (details.reason === "outside-press" &&
              details.event.target === textarea))
        ) {
          details.cancel();
          return;
        }
        onOpenChange(nextOpen);
      }}
    >
      <PopoverTrigger
        render={
          <InputGroupButton
            size="icon-sm"
            className="-ml-2 translate-y-1"
            disabled={disabled}
            aria-label="Choose skills"
            aria-expanded={open}
            aria-haspopup="listbox"
          />
        }
      >
        <QuietIcon name="plus" />
      </PopoverTrigger>
      <PopoverContent
        density="compact"
        anchor={composerRef}
        side="top"
        align="start"
        sideOffset={8}
        initialFocus={false}
        finalFocus={false}
        className="w-(--anchor-width) max-w-[calc(100vw-2rem)] overflow-hidden"
      >
        <PopoverTitle className="sr-only">Choose skills</PopoverTitle>
        <Command
          variant="embedded"
          shouldFilter={false}
          value={active?.name ?? ""}
          onValueChange={setActiveName}
        >
          <CommandList
            id="chat-skill-list"
            aria-label="Skills"
            className="max-h-[min(320px,45vh)]"
          >
            {skillsQuery.isPending || skillsQuery.isFetching ? (
              <div
                className="flex flex-col gap-3 p-3"
                role="status"
                aria-label="Loading skills"
              >
                {[0, 1, 2].map((row) => (
                  <Skeleton key={row} className="h-5 w-4/5" />
                ))}
              </div>
            ) : skillsQuery.isError ? (
              <Empty role="alert">
                <EmptyHeader>
                  <EmptyTitle>Couldn’t load skills</EmptyTitle>
                  <EmptyDescription>Try again in a moment.</EmptyDescription>
                </EmptyHeader>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => void skillsQuery.refetch()}
                >
                  <QuietIcon name="refresh" data-icon="inline-start" />
                  Retry
                </Button>
              </Empty>
            ) : !skills.length ? (
              <p className="px-3 py-4 text-sm text-muted-foreground">
                {query ? "No matching skills." : "No enabled skills installed."}
              </p>
            ) : (
              <CommandGroup>
                {skills.map((skill) => {
                  const selected = selectedNames.includes(skill.name);
                  const atLimit = selectedNames.length >= maxSelectedSkills;
                  return (
                    <CommandItem
                      key={skill.name}
                      id={`skill-option-${skill.name}`}
                      value={skill.name}
                      disabled={!selected && atLimit}
                      data-checked={selected}
                      onSelect={() => {
                        if (!selected && !atLimit) onSelectSkill(skill);
                      }}
                    >
                      <QuietIcon name="list" />
                      <span className="shrink-0 text-sm">
                        {skill.name
                          .replaceAll("-", " ")
                          .replace(/\b\w/g, (letter) => letter.toUpperCase())}
                      </span>
                      <span
                        className="min-w-0 flex-1 truncate text-sm text-muted-foreground"
                        title={skill.description}
                      >
                        {skill.description}
                      </span>
                    </CommandItem>
                  );
                })}
              </CommandGroup>
            )}
          </CommandList>
        </Command>
        {selectedNames.length >= maxSelectedSkills && (
          <p className="px-3 py-2 text-xs text-muted-foreground">
            Maximum 8 skills selected
          </p>
        )}
      </PopoverContent>
    </Popover>
  );
}
