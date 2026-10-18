import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Link,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router-dom";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { QuietIcon } from "@/components/QuietIcon";
import { Modal } from "@/components/Modal";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import {
  requestedBridge,
  requestedDomains,
  studioFrameSource,
  studioKeys,
  studiosApi,
} from "./api";
import type { BridgePermission, StudioDetail, StudioRevision } from "./api";
import { StudioSessionPanel } from "./StudioSessionPanel";
import { useStudioBridge } from "./useStudioBridge";

const bridgeLabel: Record<BridgePermission, string> = {
  storage: "Keep its own data on this computer",
  agent: "Send messages to the agents in its session",
  projectFilesRead: "Read the files of its session's Project",
  projectFilesReadWrite: "Read and write the files of its session's Project",
};

const statusLabel: Record<StudioRevision["status"], string> = {
  ready: "Ready",
  awaiting_approval: "Awaiting approval",
  rejected: "Rejected",
};

function ApprovalBanner({
  studio,
  revision,
}: {
  studio: StudioDetail;
  revision: StudioRevision;
}) {
  const client = useQueryClient();
  const decide = useMutation({
    mutationFn: (decision: "approve" | "reject") =>
      studiosApi.decide(studio.id, revision.revision, decision),
    onSuccess: () => client.invalidateQueries({ queryKey: studioKeys.all }),
  });
  const domains = requestedDomains(revision, studio.approvedPermissions);
  const bridge = requestedBridge(revision, studio.approvedPermissions);
  return (
    <Alert className="studio-approval">
      <QuietIcon name="settings" />
      <AlertTitle>Revision {revision.revision} needs your approval</AlertTitle>
      <AlertDescription>
        <p>
          {revision.author.replace(/^agent:/, "Agent ")} asks this studio to:
        </p>
        <ul className="studio-domains">
          {domains.map((domain) => (
            <li key={domain}>
              Reach <code>https://{domain}</code>
            </li>
          ))}
          {bridge.map((permission) => (
            <li key={permission}>{bridgeLabel[permission]}</li>
          ))}
        </ul>
        <p>
          {studio.activeRevision
            ? `The studio keeps running revision ${studio.activeRevision} until you decide.`
            : "The studio stays closed until you decide."}
        </p>
        <ErrorNotice error={decide.error} />
        <div className="flex flex-wrap gap-2">
          <Button
            disabled={decide.isPending}
            onClick={() => decide.mutate("approve")}
            type="button"
          >
            Approve
          </Button>
          <Button
            disabled={decide.isPending}
            onClick={() => decide.mutate("reject")}
            type="button"
            variant="outline"
          >
            Reject
          </Button>
        </div>
      </AlertDescription>
    </Alert>
  );
}

function RevisionList({ studio }: { studio: StudioDetail }) {
  const client = useQueryClient();
  const activate = useMutation({
    mutationFn: (revision: number) => studiosApi.activate(studio.id, revision),
    onSuccess: () => client.invalidateQueries({ queryKey: studioKeys.all }),
  });
  return (
    <ScrollArea
      className="studio-revisions"
      viewportProps={{ "aria-label": "Revisions" }}
    >
      <h2>Revisions</h2>
      <ErrorNotice error={activate.error} />
      <ol>
        {studio.revisions.map((revision) => (
          <li key={revision.revision}>
            <div className="flex items-center justify-between gap-2">
              <strong>Revision {revision.revision}</strong>
              {revision.active ? (
                <Badge>Active</Badge>
              ) : (
                <Badge variant="outline">{statusLabel[revision.status]}</Badge>
              )}
            </div>
            <p className="text-xs text-muted-foreground">
              {revision.author} · {revision.fileCount} files ·{" "}
              {new Date(revision.createdAt).toLocaleString()}
            </p>
            {revision.permissions.network.length ? (
              <p className="text-xs text-muted-foreground">
                Network: {revision.permissions.network.join(", ")}
              </p>
            ) : null}
            {revision.permissions.storage ||
            revision.permissions.agent ||
            revision.permissions.projectFiles ? (
              <p className="text-xs text-muted-foreground">
                Bridge:{" "}
                {[
                  revision.permissions.storage ? "storage" : null,
                  revision.permissions.agent ? "agent" : null,
                  revision.permissions.projectFiles
                    ? `project files (${revision.permissions.projectFiles})`
                    : null,
                ]
                  .filter(Boolean)
                  .join(", ")}
              </p>
            ) : null}
            {revision.status === "ready" && !revision.active ? (
              <Button
                disabled={activate.isPending}
                onClick={() => activate.mutate(revision.revision)}
                size="sm"
                type="button"
                variant="outline"
              >
                Use this revision
              </Button>
            ) : null}
          </li>
        ))}
      </ol>
    </ScrollArea>
  );
}

function DeleteStudio({
  studio,
  onClose,
}: {
  studio: StudioDetail;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const remove = useMutation({
    mutationFn: () => studiosApi.remove(studio.id),
    onSuccess: async () => {
      client.removeQueries({ queryKey: studioKeys.detail(studio.id) });
      await client.invalidateQueries({ queryKey: studioKeys.all });
      navigate("/studios");
    },
  });
  return (
    <Modal
      title={`Delete ${studio.name}?`}
      busy={remove.isPending}
      onClose={onClose}
      footer={
        <div className="flex flex-wrap justify-end gap-2">
          <Button
            disabled={remove.isPending}
            onClick={onClose}
            type="button"
            variant="outline"
          >
            Cancel
          </Button>
          <Button
            disabled={remove.isPending}
            onClick={() => remove.mutate()}
            type="button"
            variant="destructive"
          >
            Delete studio
          </Button>
        </div>
      }
    >
      <p>This removes every revision and its files. removed too.</p>
      <ErrorNotice error={remove.error} />
    </Modal>
  );
}

function StudioView({ studio }: { studio: StudioDetail }) {
  const [deleting, setDeleting] = useState(false);
  const [params, setParams] = useSearchParams();
  const projectId = params.get("project") || null;
  const frame = useRef<HTMLIFrameElement>(null);
  const pending = studio.revisions.find(
    (revision) => revision.status === "awaiting_approval",
  );
  const active = studio.activeRevision;
  const activePermissions = studio.revisions.find(
    (revision) => revision.revision === active,
  )?.permissions ?? { network: [] };
  const session = useQuery({
    queryKey: studioKeys.session(studio.id, projectId),
    queryFn: () => studiosApi.openSession(studio.id, projectId),
    staleTime: Infinity,
  });
  const conversationId = session.data?.conversationId;
  const conversation = useQuery({
    queryKey: studioKeys.conversation(conversationId ?? ""),
    queryFn: ({ signal }) => studiosApi.conversation(conversationId!, signal),
    enabled: Boolean(conversationId),
    refetchInterval: (query) => (query.state.data?.activeRun ? 1000 : 3000),
  });
  const activity = useStudioBridge({
    frame,
    studio,
    revision: active ?? 0,
    permissions: activePermissions,
    session: session.data ?? null,
    messages: conversation.data?.messages,
  });
  return (
    <div className="studio-page">
      <header className="studio-bar">
        <Button
          aria-label="All studios"
          nativeButton={false}
          render={<Link to="/studios" />}
          size="icon-sm"
          title="All studios"
          variant="ghost"
        >
          <QuietIcon name="back" />
        </Button>
        <div className="min-w-0 flex-1">
          <h1 className="truncate">{studio.name}</h1>
          <p className="truncate text-xs text-muted-foreground">
            {active ? `Revision ${active}` : "No ready revision"}
            {studio.description ? ` · ${studio.description}` : ""}
          </p>
        </div>
        <Button
          onClick={() => setDeleting(true)}
          size="sm"
          type="button"
          variant="ghost"
        >
          Delete
        </Button>
      </header>
      {pending ? <ApprovalBanner revision={pending} studio={studio} /> : null}
      <div className="studio-body">
        {active && studio.entry && !session.isPending ? (
          <iframe
            className="studio-frame"
            key={`${active}:${conversationId ?? "closed"}`}
            ref={frame}
            sandbox="allow-scripts"
            src={studioFrameSource(studio.id, active, studio.entry)}
            title={studio.name}
          />
        ) : (
          <div className="studio-frame studio-frame-empty">
            <p>
              {active && session.isPending
                ? "Opening the studio session…"
                : "This studio has no revision you can open yet."}
            </p>
          </div>
        )}
        <Tabs className="studio-side" defaultValue="session">
          <TabsList aria-label="Studio panels" className="studio-side-tabs">
            <TabsTrigger value="session">Session</TabsTrigger>
            <TabsTrigger value="revisions">Revisions</TabsTrigger>
          </TabsList>
          <TabsContent className="studio-side-panel" value="session">
            <StudioSessionPanel
              activity={activity}
              conversation={conversation.data}
              onProjectChange={(next) =>
                setParams(next ? { project: next } : {}, { replace: true })
              }
              open={Boolean(active && studio.entry)}
              projectId={projectId}
              session={session.data}
              sessionError={session.error}
              studio={studio}
            />
          </TabsContent>
          <TabsContent className="studio-side-panel" value="revisions">
            <RevisionList studio={studio} />
          </TabsContent>
        </Tabs>
      </div>
      {deleting ? (
        <DeleteStudio onClose={() => setDeleting(false)} studio={studio} />
      ) : null}
    </div>
  );
}

export function StudioPage() {
  const { id = "" } = useParams<{ id: string }>();
  const query = useQuery({
    queryKey: studioKeys.detail(id),
    queryFn: ({ signal }) => studiosApi.detail(id, signal),
    refetchInterval: 4000,
  });
  return (
    <AsyncContent
      pending={query.isPending}
      error={query.error}
      retry={query.refetch}
    >
      {query.data ? <StudioView studio={query.data} /> : null}
    </AsyncContent>
  );
}
