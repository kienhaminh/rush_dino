import { useMemo } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Wrench } from "lucide-react";
import { Link, useNavigate, useParams } from "react-router-dom";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { spaceKeys, spacesApi, type SpaceView } from "@/features/spaces/api";
import { buildKeys } from "./api";
import { BuildGate } from "./BuildGate";
import { BuildWorkspace } from "./BuildWorkspace";

export function BuildSpacePage() {
  const { sessionId } = useParams<{ sessionId?: string }>();
  const navigate = useNavigate();
  const client = useQueryClient();

  const spacesQuery = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
  });

  const buildSpace: SpaceView | undefined = useMemo(
    () => spacesQuery.data?.find((space) => space.id === "build"),
    [spacesQuery.data],
  );
  const spaceReady = Boolean(buildSpace?.installed && buildSpace.enabled);

  const installMutation = useMutation({
    mutationFn: () => spacesApi.install("builtin:build"),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: spaceKeys.all }),
        client.invalidateQueries({ queryKey: spaceKeys.catalog }),
        client.invalidateQueries({ queryKey: buildKeys.all }),
      ]);
    },
  });

  const enableMutation = useMutation({
    mutationFn: () => spacesApi.toggle("build", true),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: spaceKeys.all }),
        client.invalidateQueries({ queryKey: buildKeys.all }),
      ]);
    },
  });

  return (
    <section
      className="flex h-full min-h-0 flex-1 flex-col"
      aria-label="Build Space"
    >
      <AsyncContent
        pending={spacesQuery.isPending}
        error={spacesQuery.error}
        retry={() => spacesQuery.refetch()}
        pendingTitle="Loading Build Space..."
        errorTitle="Unable to load Spaces"
      >
        {!buildSpace || !buildSpace.installed ? (
          <BuildGate error={installMutation.error}>
            <EmptyState
              title="Build Space is not installed"
              description="Install the built-in Build Space to manage coding projects, isolated git branches, and autonomous team workflows."
            >
              <div className="flex flex-wrap items-center justify-center gap-2">
                <Button
                  onClick={() => installMutation.mutate()}
                  disabled={installMutation.isPending}
                >
                  <Wrench />
                  Install Build
                </Button>
                <Button
                  variant="secondary"
                  nativeButton={false}
                  render={<Link to="/spaces" />}
                >
                  Open Spaces
                </Button>
              </div>
            </EmptyState>
          </BuildGate>
        ) : !spaceReady ? (
          <BuildGate error={enableMutation.error}>
            <EmptyState
              title="Build Space is turned off"
              description="Turn on Build Space to launch engineering sessions and share prompts with your bot team."
            >
              <div className="flex flex-wrap items-center justify-center gap-2">
                <Button
                  onClick={() => enableMutation.mutate()}
                  disabled={enableMutation.isPending}
                >
                  Enable Build Space
                </Button>
                <Button
                  variant="secondary"
                  nativeButton={false}
                  render={<Link to="/spaces" />}
                >
                  Open Spaces
                </Button>
              </div>
            </EmptyState>
          </BuildGate>
        ) : (
          <BuildWorkspace
            sessionId={sessionId}
            onSelectSession={(nextId) => navigate(`/spaces/build/${nextId}`)}
            onClearSession={() => navigate("/spaces/build")}
          />
        )}
      </AsyncContent>
    </section>
  );
}
