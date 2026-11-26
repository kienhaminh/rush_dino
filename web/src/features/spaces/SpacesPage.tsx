import { type FormEvent, useState } from "react";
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
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "../../components/AsyncContent";
import { PageHeading } from "../../components/PageHeading";
import { agentKeys } from "../agents/api";
import { brainKeys } from "../brain/api";
import { spaceKeys, spacesApi, type SpaceCatalogItem, type SpaceView } from "./api";

function displaySpaceName(id: string): string {
  if (!id) return id;
  return id.charAt(0).toUpperCase() + id.slice(1);
}

export function SpacesPage() {
  const client = useQueryClient();
  const [source, setSource] = useState("");
  const [lastBackup, setLastBackup] = useState<{
    id: string;
    backup: string | null;
  } | null>(null);

  const query = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
  });
  const catalogQuery = useQuery({
    queryKey: spaceKeys.catalog,
    queryFn: ({ signal }) => spacesApi.catalog(signal),
  });

  const invalidateSpaceDependents = () => {
    void client.invalidateQueries({ queryKey: spaceKeys.all });
    void client.invalidateQueries({ queryKey: spaceKeys.catalog });
    void client.invalidateQueries({ queryKey: agentKeys.all });
    void client.invalidateQueries({ queryKey: brainKeys.skills });
  };

  const install = useMutation({
    mutationFn: (pkgSource: string) => spacesApi.install(pkgSource),
    onSuccess: () => {
      setSource("");
      setLastBackup(null);
      invalidateSpaceDependents();
    },
  });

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
  const catalog = Array.isArray(catalogQuery.data) ? catalogQuery.data : [];
  const availableSpaces = catalog.filter(
    (item) => !spaces.some((installed) => installed.id === item.id),
  );
  const busy = install.isPending || toggle.isPending || uninstall.isPending;

  const handleInstall = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const trimmed = source.trim();
    if (!trimmed || busy) return;
    install.mutate(trimmed);
  };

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
        subtitle="Install, enable, disable, or uninstall standalone Space extension modules."
      />

      <form
        onSubmit={handleInstall}
        className="mb-4"
      >
        <Input
          aria-label="Space package source"
          placeholder="Local package folder path or git URL (press Enter to install)"
          value={source}
          onChange={(e) => setSource(e.target.value)}
          disabled={busy}
        />
      </form>

      <ErrorNotice error={install.error ?? toggle.error ?? uninstall.error} />

      {lastBackup ? (
        <Alert className="mb-4">
          <AlertDescription>
            Removed <strong>{lastBackup.id}</strong>
            {lastBackup.backup ? (
              <>
                {" "}
                and saved database backup at{" "}
                <code className="font-mono">{lastBackup.backup}</code>
              </>
            ) : null}
            .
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
                      <span className="inline-flex items-center gap-2">
                        <span>{space.id}</span>
                        {space.version ? (
                          <Badge variant="outline">v{space.version}</Badge>
                        ) : null}
                      </span>
                    </CardTitle>
                    <div className="flex items-center gap-2">
                      <Badge
                        variant={space.enabled ? "secondary" : "outline"}
                      >
                        {space.enabled ? "Enabled" : "Off"}
                      </Badge>
                      <Badge variant="outline">
                        {space.installed ? "Tables ready" : "Not migrated"}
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
                      {space.enabled
                        ? space.screens.slice(0, 1).map((primaryScreen) => (
                            <Button
                              key={primaryScreen.id}
                              variant="default"
                              nativeButton={false}
                              render={<Link to={primaryScreen.route} />}
                            >
                              Open {primaryScreen.label}
                            </Button>
                          ))
                        : null}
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
                      {!space.enabled ? (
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
        ) : availableSpaces.length ? (
          <p className="mb-4 text-sm text-muted-foreground">
            No Spaces installed yet. Install a built-in Space below or enter a
            local path or git URL above.
          </p>
        ) : (
          <EmptyState
            title="No Spaces installed"
            description="RushDino starts clean without bundled Space extensions. Install a Space folder or git repository above, or run `rushdino space install <path-or-git-url>`."
          />
        )}

        {availableSpaces.length ? (
          <section
            aria-label="Available Spaces"
            className={spaces.length ? "mt-6" : undefined}
          >
            <h2 className="mb-3 text-sm font-semibold text-foreground">
              Available Spaces
            </h2>
            <div className="grid gap-4 md:grid-cols-2">
              {availableSpaces.map((item: SpaceCatalogItem) => (
                <Card key={item.id}>
                  <CardHeader>
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <CardTitle>
                        <span className="inline-flex items-center gap-2">
                          <span>{displaySpaceName(item.id)}</span>
                          {item.version ? (
                            <Badge variant="outline">v{item.version}</Badge>
                          ) : null}
                        </span>
                      </CardTitle>
                      <Badge variant="outline">Built-in</Badge>
                    </div>
                    <CardDescription>{item.description}</CardDescription>
                  </CardHeader>
                  <CardContent>
                    <Button
                      type="button"
                      disabled={busy}
                      onClick={() => install.mutate(item.source)}
                    >
                      {install.isPending && install.variables === item.source
                        ? "Installing…"
                        : `Install ${displaySpaceName(item.id)}`}
                    </Button>
                  </CardContent>
                </Card>
              ))}
            </div>
          </section>
        ) : null}
      </AsyncContent>
    </ScrollArea>
  );
}
