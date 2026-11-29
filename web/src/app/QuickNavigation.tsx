import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import {
  Command,
  CommandInput,
  CommandList,
  CommandEmpty,
  CommandGroup,
  CommandItem,
} from "@/components/ui/command";
import { agentKeys, agentsApi } from "@/features/agents/api";
import { spaceKeys, spacesApi } from "@/features/spaces/api";
import { Modal } from "@/components/Modal";

export function QuickNavigation({ onClose }: { onClose: () => void }) {
  const navigate = useNavigate();
  const agentsQuery = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
    retry: false,
    staleTime: 10000,
  });
  const spacesQuery = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
    retry: false,
    staleTime: 10000,
  });

  const peerBots = (agentsQuery.data?.items ?? []).filter(
    (agent) => agent.id !== "main",
  );
  const installedSpaces = (spacesQuery.data ?? []).filter(
    (space) => space.installed && space.screens.length > 0,
  );
  const pages = [
    {
      label: "Team Activity",
      detail: "Daily bot log",
      to: "/team-activity",
    },
    { label: "Brain", detail: "Memory, pins, dreams, skills", to: "/brain" },
    { label: "Board", detail: "Kanban tasks for bots", to: "/board" },
    {
      label: "Channels",
      detail: "Outside chats on Telegram",
      to: "/channels",
    },
    { label: "Spaces", detail: "Domain modules", to: "/spaces" },
    { label: "General", detail: "Settings", to: "/settings" },
    {
      label: "Providers",
      detail: "Settings",
      to: "/settings?section=providers",
    },
    {
      label: "Security & approvals",
      detail: "Settings",
      to: "/settings?section=security",
    },
    {
      label: "Usage & metrics",
      detail: "Settings",
      to: "/settings?section=metrics",
    },
  ];

  const select = (to: string) => {
    navigate(to);
    onClose();
  };

  return (
    <Modal title="Search workspace" onClose={onClose}>
      <Command label="Search bots, spaces, pages">
        <CommandInput
          autoFocus
          aria-label="Search bots, spaces, pages"
          placeholder="Search bots, spaces, pages…"
        />
        <CommandList className="max-h-none overflow-visible">
          <CommandEmpty>No matching bots, spaces, or pages.</CommandEmpty>
          <CommandGroup heading="Bots">
            <CommandItem
              key="main"
              value="Dino main primary bot chat"
              onSelect={() => select("/chat")}
            >
              <span>Dino</span>
              <span className="ml-auto text-muted-foreground">Primary bot</span>
            </CommandItem>
            {peerBots.map((bot) => (
              <CommandItem
                key={bot.id}
                value={`${bot.name} ${bot.id} ${bot.description}`}
                onSelect={() => select(`/chat/${encodeURIComponent(bot.id)}`)}
              >
                <span>{bot.name}</span>
                <span className="ml-auto max-w-[180px] truncate text-muted-foreground">
                  {bot.description || "Bot"}
                </span>
              </CommandItem>
            ))}
          </CommandGroup>
          <CommandGroup heading="Pages">
            {pages.map((item) => (
              <CommandItem
                key={item.to}
                value={`${item.label} ${item.detail} ${item.to}`}
                onSelect={() => select(item.to)}
              >
                <span>{item.label}</span>
                <span className="ml-auto text-muted-foreground">
                  {item.detail}
                </span>
              </CommandItem>
            ))}
          </CommandGroup>
          {installedSpaces.length > 0 ? (
            <CommandGroup heading="Spaces">
              {installedSpaces.flatMap((space) =>
                space.screens.map((screen) => (
                  <CommandItem
                    key={`${space.id}:${screen.id}`}
                    value={`space ${space.id} ${screen.label} ${space.description}`}
                    onSelect={() => select(screen.route)}
                  >
                    <span>{screen.label}</span>
                    <span className="ml-auto text-muted-foreground">
                      {space.id}
                    </span>
                  </CommandItem>
                )),
              )}
            </CommandGroup>
          ) : null}
        </CommandList>
      </Command>
    </Modal>
  );
}
