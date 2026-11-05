import { useQuery } from "@tanstack/react-query";
import { Link, useLocation } from "react-router-dom";
import { MessageCircle, Send } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import {
  SidebarGroup,
  SidebarGroupLabel,
  SidebarGroupContent,
  SidebarMenu,
  SidebarMenuItem,
  SidebarMenuButton,
  useSidebar,
} from "@/components/ui/sidebar";
import { channelKeys, channelsApi } from "./api";
import { conversationTitle } from "./conversationTitle";

export function ChannelSidebar() {
  const { pathname } = useLocation();
  const { setOpenMobile } = useSidebar();
  const conversations = useQuery({
    queryKey: channelKeys.all,
    queryFn: ({ signal }) => channelsApi.conversations(signal),
    refetchInterval: 5000,
  });
  const pairing = useQuery({
    queryKey: channelKeys.pairing,
    queryFn: ({ signal }) => channelsApi.pairing(signal),
    refetchInterval: 5000,
  });
  const telegram =
    conversations.data?.items.filter((c) => c.source === "telegram") ?? [];
  const nav = (to: string, title: string, icon: React.ReactNode) => (
    <SidebarMenuItem key={to}>
      <SidebarMenuButton
        isActive={pathname === to}
        aria-current={pathname === to ? "page" : undefined}
        render={<Link to={to} onClick={() => setOpenMobile(false)} />}
      >
        {icon}
        <span className="truncate">{title}</span>
      </SidebarMenuButton>
    </SidebarMenuItem>
  );
  return (
    <>
      <SidebarGroup>
        <SidebarGroupLabel>Home</SidebarGroupLabel>
        <SidebarGroupContent>
          <SidebarMenu>
            {nav("/chat", "Main chat", <MessageCircle />)}
          </SidebarMenu>
        </SidebarGroupContent>
      </SidebarGroup>
      <SidebarGroup>
        <SidebarGroupLabel>Telegram</SidebarGroupLabel>
        <SidebarGroupContent>
          <SidebarMenu>
            {conversations.isSuccess &&
              telegram.length === 0 &&
              nav("/chat/telegram", "Open Telegram", <Send />)}
            {telegram.map((c) =>
              nav(
                `/chat/telegram/${encodeURIComponent(c.id)}`,
                conversationTitle(c, pairing.data?.paired_users),
                <Send />,
              ),
            )}
          </SidebarMenu>
          {conversations.isPending && <Skeleton className="mx-2 h-8" />}
          {conversations.isError ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => void conversations.refetch()}
            >
              Unable to load channels · Retry
            </Button>
          ) : null}
        </SidebarGroupContent>
      </SidebarGroup>
    </>
  );
}
