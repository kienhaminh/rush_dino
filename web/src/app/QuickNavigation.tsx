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
export function QuickNavigation({ onClose }: { onClose: () => void }) {
  const navigate = useNavigate();
  const entries = [
    { label: "Dino", detail: "Main conversation", to: "/chat" },
    { label: "Agents", detail: "Workspace", to: "/agents" },
    {
      label: "Team Activity",
      detail: "Agent communication",
      to: "/agents?view=activity",
    },
    { label: "Learning", detail: "Dream changes and pins", to: "/learning" },
    { label: "Brain", detail: "Memory, skills", to: "/brain" },
    { label: "Spaces", detail: "Domain modules", to: "/spaces" },
    { label: "General", detail: "Settings", to: "/settings" },
    {
      label: "Providers",
      detail: "Settings",
      to: "/settings?section=providers",
    },
  ];
  return (
    <Modal title="Search workspace" onClose={onClose}>
      <Command label="Search pages">
        <CommandInput
          autoFocus
          aria-label="Search pages"
          placeholder="Search pages…"
        />
        <CommandList className="max-h-none overflow-visible">
          <CommandEmpty>No matching pages.</CommandEmpty>
          <CommandGroup heading="Pages">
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
