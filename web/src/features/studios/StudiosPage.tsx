import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { QuietIcon } from "@/components/QuietIcon";
import { Badge } from "@/components/ui/badge";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { AsyncContent, EmptyState } from "../../components/AsyncContent";
import { studioKeys, studiosApi } from "./api";
import type { StudioSummary } from "./api";

function StudioCard({ studio }: { studio: StudioSummary }) {
  return (
    <Card className="studio-card">
      <CardHeader>
        <CardTitle>
          <h2>
            <Link className="studio-card-open" to={`/studios/${studio.id}`}>
              {studio.name}
            </Link>
          </h2>
        </CardTitle>
        <CardDescription>
          {studio.description || "A studio built with Dino."}
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        <span>
          {studio.activeRevision
            ? `Revision ${studio.activeRevision}`
            : "No ready revision"}
        </span>
        {studio.awaitingApproval ? (
          <Badge variant="secondary">Awaiting approval</Badge>
        ) : null}
      </CardContent>
    </Card>
  );
}

export function StudiosPage() {
  const client = useQueryClient();
  const query = useQuery({
    queryKey: studioKeys.all,
    queryFn: ({ signal }) => studiosApi.list(signal),
  });
  const studios = query.data?.studios ?? [];

  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Studios",
        className: "page studios-page",
        role: "region",
      }}
    >
      <div className="collection-toolbar">
        <span aria-live="polite" className="text-xs text-muted-foreground">
          {query.data
            ? `${studios.length} ${studios.length === 1 ? "studio" : "studios"}`
            : ""}
        </span>
        <Button
          className="ml-auto"
          aria-label="Refresh studios"
          disabled={query.isFetching}
          onClick={() =>
            void client.invalidateQueries({ queryKey: studioKeys.all })
          }
          size="icon-sm"
          title="Refresh studios"
          type="button"
          variant="ghost"
        >
          <QuietIcon
            name="refresh"
            aria-hidden="true"
            className={
              query.isFetching
                ? "animate-spin motion-reduce:animate-none"
                : undefined
            }
          />
        </Button>
      </div>
      <AsyncContent
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      >
        {studios.length ? (
          <div className="agent-grid">
            {studios.map((studio) => (
              <StudioCard key={studio.id} studio={studio} />
            ))}
          </div>
        ) : (
          <EmptyState
            title="No studios yet"
            description="Ask Dino to build one in chat, such as a music studio or a video-editing studio."
          >
            <Button
              nativeButton={false}
              render={<Link to="/chat" />}
              variant="outline"
            >
              Open chat
            </Button>
          </EmptyState>
        )}
      </AsyncContent>
    </ScrollArea>
  );
}
