import {
  type FormEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Boxes, Code2, FileText, Package, type LucideIcon } from "lucide-react";
import { Link, useSearchParams } from "react-router-dom";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "@/components/AsyncContent";
import { PageActions } from "@/components/PageActions";
import { agentKeys } from "../agents/api";
import { brainKeys } from "../brain/api";
import {
  spaceKeys,
  spacesApi,
  type SpaceCatalogItem,
  type SpaceView,
} from "./api";

function displaySpaceName(id: string): string {
  if (!id) return id;
  return id.charAt(0).toUpperCase() + id.slice(1);
}

/** The tile art: the Space's screen icon when it names one we know. */
function spaceIcon(id: string, screenIcon?: string): LucideIcon {
  if (screenIcon === "code" || id === "build" || id === "coding") return Code2;
  if (screenIcon === "file" || id === "office") return FileText;
  return Boxes;
}

export function SpacesPage() {
  const client = useQueryClient();
  const [searchParams] = useSearchParams();
  const selectedSpace = searchParams.get("space");
  const [showSource, setShowSource] = useState(false);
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
      setShowSource(false);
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
      <div className="mx-auto flex w-full max-w-240 flex-col gap-7">
        <div className="flex flex-col gap-3">
          <h1 className="sr-only">Spaces</h1>
          <PageActions>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              aria-expanded={showSource}
              aria-controls="space-package-source"
              onClick={() => setShowSource((open) => !open)}
            >
              <Package />
              Install from package
            </Button>
          </PageActions>
          <p className="text-sm text-muted-foreground">
            Each Space is its own workspace, with the tools and bots that fit
            it.
          </p>

          {showSource ? (
            <form id="space-package-source" onSubmit={handleInstall}>
              <Input
                autoFocus
                aria-label="Space package source"
                placeholder="Local package folder or git URL, then press Enter to install"
                value={source}
                onChange={(e) => setSource(e.target.value)}
                disabled={busy}
              />
            </form>
          ) : null}

          <ErrorNotice
            error={install.error ?? toggle.error ?? uninstall.error}
          />

          {lastBackup ? (
            <Alert appearance="inline">
              <AlertDescription>
                Removed <strong>{lastBackup.id}</strong>
                {lastBackup.backup ? (
                  <>
                    {" "}
                    and saved a database backup at{" "}
                    <code className="font-mono">{lastBackup.backup}</code>
                  </>
                ) : null}
                .
              </AlertDescription>
            </Alert>
          ) : null}
        </div>

        <AsyncContent
          pending={query.isPending}
          error={query.error}
          retry={query.refetch}
        >
          <SpaceSection label="Your Spaces">
            {spaces.length ? (
              <TileGrid>
                {spaces.map((space) => (
                  <InstalledTile
                    key={space.id}
                    space={space}
                    selected={space.id === selectedSpace}
                    busy={busy}
                    toggling={
                      toggle.isPending && toggle.variables?.id === space.id
                    }
                    uninstalling={
                      uninstall.isPending && uninstall.variables === space.id
                    }
                    onToggle={() =>
                      toggle.mutate({ id: space.id, enabled: !space.enabled })
                    }
                    onUninstall={() => uninstall.mutate(space.id)}
                  />
                ))}
              </TileGrid>
            ) : availableSpaces.length ? (
              <p className="px-0.5 text-sm text-muted-foreground">
                No Spaces installed yet. Install one below, or from a package
                folder or git URL.
              </p>
            ) : (
              <EmptyState
                title="No Spaces installed"
                description="RushDino starts clean without bundled Space extensions. Install a Space folder or git repository from a package, or run `rushdino space install <path-or-git-url>`."
              />
            )}
          </SpaceSection>

          {availableSpaces.length ? (
            <SpaceSection label="Available Spaces">
              <TileGrid>
                {availableSpaces.map((item) => (
                  <CatalogTile
                    key={item.id}
                    item={item}
                    busy={busy}
                    installing={
                      install.isPending && install.variables === item.source
                    }
                    onInstall={() => install.mutate(item.source)}
                  />
                ))}
              </TileGrid>
            </SpaceSection>
          ) : null}
        </AsyncContent>
      </div>
    </ScrollArea>
  );
}

function SpaceSection({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  return (
    <section aria-label={label} className="flex flex-col gap-2.5">
      <h2 className="px-0.5 text-sm text-subtle-foreground">{label}</h2>
      {children}
    </section>
  );
}

function TileGrid({ children }: { children: ReactNode }) {
  return (
    <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">{children}</div>
  );
}

function SpaceTile({
  id,
  name,
  description,
  icon: Icon,
  selected = false,
  children,
  footer,
}: {
  id: string;
  name: string;
  description: string;
  icon: LucideIcon;
  selected?: boolean;
  children?: ReactNode;
  footer: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (selected) ref.current?.scrollIntoView?.({ block: "nearest" });
  }, [selected]);
  return (
    <div
      ref={ref}
      role="article"
      aria-labelledby={`space-${id}-name`}
      aria-current={selected ? "true" : undefined}
      className="flex rounded-xl aria-[current=true]:ring-1 aria-[current=true]:ring-hair-strong"
    >
      <Card variant="flush" className="flex-1">
        <div className="flex min-h-32 flex-1 flex-col gap-3.5 py-3.5 pr-3.5 pl-4">
          <div className="flex items-start gap-3">
            <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-background text-icon ring-1 ring-hair">
              <Icon
                className="size-4.5"
                strokeWidth={1.75}
                aria-hidden="true"
              />
            </span>
            <div className="flex min-w-0 flex-col gap-0.5">
              <h3 id={`space-${id}-name`} className="text-base font-medium">
                {name}
              </h3>
              <p className="text-sm text-muted-foreground">{description}</p>
            </div>
          </div>
          {children}
          <div className="mt-auto flex flex-wrap items-center gap-2 pl-12">
            {footer}
          </div>
        </div>
      </Card>
    </div>
  );
}

function InstalledTile({
  space,
  selected,
  busy,
  toggling,
  uninstalling,
  onToggle,
  onUninstall,
}: {
  space: SpaceView;
  selected: boolean;
  busy: boolean;
  toggling: boolean;
  uninstalling: boolean;
  onToggle: () => void;
  onUninstall: () => void;
}) {
  const screens = space.enabled ? space.screens : [];
  const bots = space.bots ?? [];
  const leadBot = bots.find((b) => b.lead) ?? (space.leadBot ? { id: space.leadBot, name: space.leadBot, lead: true } : undefined);
  const peerCount = leadBot ? bots.filter((b) => b.id !== leadBot.id).length : bots.length;
  return (
    <SpaceTile
      id={space.id}
      name={displaySpaceName(space.id)}
      description={space.description}
      icon={spaceIcon(space.id, space.screens[0]?.icon)}
      selected={selected}
      footer={
        <>
          {bots.length ? (
            <p className="w-full text-xs text-subtle-foreground">
              {leadBot
                ? `Lead: ${leadBot.name}${peerCount > 0 ? ` · +${peerCount} ${peerCount === 1 ? "bot" : "bots"}` : ""}`
                : `${bots.length} ${bots.length === 1 ? "bot" : "bots"}`}
            </p>
          ) : null}
          {space.version ? (
            <span className="font-mono text-xs text-subtle-foreground">
              v{space.version}
            </span>
          ) : null}
          <div className="ml-auto flex flex-wrap items-center justify-end gap-1.5">
            {!space.enabled ? (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={busy}
                onClick={onUninstall}
              >
                {uninstalling ? "Uninstalling…" : "Uninstall"}
              </Button>
            ) : null}
            <Button
              type="button"
              variant={space.enabled ? "ghost" : "secondary"}
              size="sm"
              disabled={busy}
              onClick={onToggle}
            >
              {toggling
                ? space.enabled
                  ? "Switching off…"
                  : "Enabling…"
                : space.enabled
                  ? "Disable"
                  : "Enable"}
            </Button>
            {screens.map((screen) => (
              <Button
                key={screen.id}
                variant="secondary"
                size="sm"
                aria-label={`Open ${screen.label}`}
                nativeButton={false}
                render={<Link to={screen.route} />}
              >
                {screens.length > 1 ? `Open ${screen.label}` : "Open"}
              </Button>
            ))}
          </div>
        </>
      }
    >
      <div className="flex flex-wrap items-center gap-1.5 pl-12">
        <Badge variant={space.enabled ? "positive" : "outline"}>
          {space.enabled ? "Enabled" : "Off"}
        </Badge>
        <Badge variant="outline">
          {space.installed ? "Tables ready" : "Not migrated"}
        </Badge>
      </div>
      {space.error ? (
        <Alert appearance="inline" variant="destructive">
          <AlertDescription>{space.error}</AlertDescription>
        </Alert>
      ) : null}
    </SpaceTile>
  );
}

function CatalogTile({
  item,
  busy,
  installing,
  onInstall,
}: {
  item: SpaceCatalogItem;
  busy: boolean;
  installing: boolean;
  onInstall: () => void;
}) {
  const name = displaySpaceName(item.id);
  return (
    <SpaceTile
      id={`catalog-${item.id}`}
      name={name}
      description={item.description}
      icon={spaceIcon(item.id)}
      footer={
        <>
          <span className="text-xs text-subtle-foreground">
            {item.source.startsWith("builtin:") ? "Built-in" : item.source}
          </span>
          {item.version ? (
            <span className="font-mono text-xs text-subtle-foreground">
              v{item.version}
            </span>
          ) : null}
          <Button
            type="button"
            variant="secondary"
            size="sm"
            className="ml-auto"
            aria-label={`Install ${name}`}
            disabled={busy}
            onClick={onInstall}
          >
            {installing ? "Installing…" : "Install"}
          </Button>
        </>
      }
    />
  );
}
