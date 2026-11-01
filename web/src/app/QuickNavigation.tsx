import { useNavigate } from "react-router-dom";
import {
  Command,
  CommandInput,
  CommandList,
  CommandEmpty,
  CommandGroup,
  CommandItem,
} from "@/components/ui/command";
import { Modal } from "../components/Modal";
import type { Project } from "../features/projects/api";
export function QuickNavigation({
  projects,
  onClose,
}: {
  projects: Project[];
  onClose: () => void;
}) {
  const navigate = useNavigate();
  const entries = [
    { label: "Dino", detail: "Main conversation", to: "/chat" },
    { label: "Tasks", detail: "Background task list", to: "/inbox" },
    { label: "Workflows", detail: "Workflow runs", to: "/workflows" },
    { label: "Phase guides", detail: "Reusable Task phases", to: "/processes" },
    { label: "Agents", detail: "Workspace", to: "/agents" },
    {
      label: "Team Activity",
      detail: "Agent communication",
      to: "/agents?view=activity",
    },
    { label: "Studios", detail: "Agent-built apps", to: "/studios" },
    {
      label: "Experiments",
      detail: "Compare models on the same inputs",
      to: "/experiments",
    },
    { label: "Learning", detail: "Dream changes and pins", to: "/learning" },
    { label: "Automations", detail: "Scheduled runs", to: "/automations" },
    { label: "Brain", detail: "Memory, knowledge, skills", to: "/brain" },
    { label: "General", detail: "Settings", to: "/settings" },
    {
      label: "Providers",
      detail: "Settings",
      to: "/settings?section=providers",
    },
    ...projects.map((p) => ({
      label: p.name,
      detail: "Project",
      to: `/projects/${encodeURIComponent(p.id)}`,
    })),
  ];
  return (
    <Modal title="Search workspace" onClose={onClose}>
      <Command label="Search pages and projects">
        <CommandInput
          autoFocus
          aria-label="Search pages and projects"
          placeholder="Search pages and projects…"
        />
        <CommandList className="max-h-none overflow-visible">
          <CommandEmpty>No matching pages or projects.</CommandEmpty>
          <CommandGroup heading="Pages and projects">
            {entries.map((item) => (
              <CommandItem
                key={item.to}
                value={`${item.label} ${item.detail} ${item.to}`}
                onSelect={() => {
                  navigate(item.to);
                  onClose();
                }}
              >
                <span>{item.label}</span>
                <span className="ml-auto text-muted-foreground">
                  {item.detail}
                </span>
              </CommandItem>
            ))}
          </CommandGroup>
        </CommandList>
      </Command>
    </Modal>
  );
}
