import { ScrollArea } from "@/components/ui/scroll-area";
import { EmptyState } from "../../components/AsyncContent";

export function StudiosPage() {
  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Studios",
        className: "page studios-page",
        role: "region",
      }}
    >
      <EmptyState
        title="Coming soon"
        description="Studios, apps Dino builds for you, are on the way."
      />
    </ScrollArea>
  );
}
