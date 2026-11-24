import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "../../components/AsyncContent";
import { PageHeading } from "../../components/PageHeading";
import { agentKeys } from "../agents/api";
import { brainKeys } from "../brain/api";
import { spaceKeys, spacesApi, type SpaceView } from "./api";

export function SpacesPage() {
  const client = useQueryClient();
  const [lastBackup, setLastBackup] = useState<{
    id: string;
    backup: string;
  } | null>(null);

  const query = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
  });

  const invalidateSpaceDependents = () => {
    void client.invalidateQueries({ queryKey: spaceKeys.all });
    void client.invalidateQueries({ queryKey: agentKeys.all });
    void client.invalidateQueries({ queryKey: brainKeys.skills });
  };

  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) =>
      spacesApi.toggle(id, enabled),
    onSuccess: () => {
      setLastBackup(null);
      invalidateSpaceDependents();
    },
  });

  const uninstall = useMutation({
    mutationFn: (id: string) => spacesApi.uninstall(id),
    onSuccess: (result) => {
      setLastBackup(result);
      invalidateSpaceDependents();
    },
  });

  const spaces = Array.isArray(query.data) ? query.data : [];
  const busy = toggle.isPending || uninstall.isPending;

  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Spaces",
        className: "page",
        role: "region",
      }}
    >
      <PageHeading
        title="Spaces"
        subtitle="Plug-in domain modules with isolated tables, query tools, teammates, skills, and screens."
      />

      <ErrorNotice error={toggle.error ?? uninstall.error} />

      {lastBackup ? (
        <Alert className="mb-4">
          <AlertDescription>
            Uninstalled <strong>{lastBackup.id}</strong> and saved database
            backup at <code className="font-mono">{lastBackup.backup}</code>.
          </AlertDescription>
        </Alert>
      ) : null}

      <AsyncContent
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      >
        {spaces.length ? (
          <div className="grid gap-4 md:grid-cols-2">
            {spaces.map((space: SpaceView) => (
              <Card key={space.id}>
                <CardHeader>
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <CardTitle>
                      <span>{space.id}</span>
                    </CardTitle>
                    <div className="flex items-center gap-2">
                      <Badge
                        variant={space.enabled ? "secondary" : "outline"}
                      >
                        {space.enabled ? "Enabled" : "Off"}
                      </Badge>
                      <Badge variant="outline">
                        {space.installed ? "Installed" : "Not installed"}
                      </Badge>
                    </div>
                  </div>
                  <CardDescription>{space.description}</CardDescription>
                </CardHeader>
                <CardContent>
                  <div className="flex flex-col gap-3">
                    {space.error ? (
                      <Alert variant="destructive">
                        <AlertDescription>{space.error}</AlertDescription>
                      </Alert>
                    ) : null}
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        type="button"
                        variant={space.enabled ? "outline" : "default"}
                        disabled={busy}
                        onClick={() =>
                          toggle.mutate({
                            id: space.id,
                            enabled: !space.enabled,
                          })
                        }
                      >
                        {toggle.isPending && toggle.variables?.id === space.id
                          ? space.enabled
                            ? "Switching off…"
                            : "Enabling…"
                          : space.enabled
                            ? "Disable"
                            : "Enable"}
                      </Button>
                      {space.enabled
                        ? space.screens.map((screen) => (
                            <Button
                              key={screen.id}
                              variant="secondary"
                              nativeButton={false}
                              render={<Link to={screen.route} />}
                            >
                              Open {screen.label}
                            </Button>
                          ))
                        : null}
                      {space.installed && !space.enabled ? (
                        <Button
                          type="button"
                          variant="outline"
                          disabled={busy}
                          onClick={() => uninstall.mutate(space.id)}
                        >
                          {uninstall.isPending &&
                          uninstall.variables === space.id
                            ? "Uninstalling…"
                            : "Uninstall"}
                        </Button>
                      ) : null}
                    </div>
                  </div>
                </CardContent>
              </Card>
            ))}
          </div>
        ) : (
          <EmptyState
            title="No Spaces listed"
            description="This build does not list any Space modules."
          />
        )}
      </AsyncContent>
    </ScrollArea>
  );
}
