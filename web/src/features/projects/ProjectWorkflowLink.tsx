import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle, LoaderCircle, Search } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Spinner } from "@/components/ui/spinner";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { messageOf } from "../../lib/http";
import { projectKeys, projectsApi, workflowKeys, workflowsApi } from "./api";

export function ProjectWorkflowLink({
  projectId,
  onClose,
}: {
  projectId: string;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const [search, setSearch] = useState("");
  const [selectedWorkflowId, setSelectedWorkflowId] = useState("");
  const workflowsQuery = useQuery({
    queryKey: workflowKeys.all,
    queryFn: ({ signal }) => workflowsApi.list(signal),
  });
  const projectQuery = useQuery({
    queryKey: projectKeys.detail(projectId),
    queryFn: ({ signal }) => projectsApi.get(projectId, signal),
  });
  const link = useMutation({
    mutationFn: (workflowId: string) =>
      projectsApi.linkWorkflow(projectId, workflowId),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: projectKeys.all });
      onClose();
    },
  });

  const workflows = workflowsQuery.data?.items ?? [];
  const linkedWorkflowIds = new Set(
    projectQuery.data?.workflows.map((workflow) => workflow.workflowId) ?? [],
  );
  const unlinkedWorkflows = workflows.filter(
    (workflow) => !linkedWorkflowIds.has(workflow.workflowId),
  );
  const term = search.trim().toLocaleLowerCase();
  const filteredWorkflows = unlinkedWorkflows.filter(
    (workflow) =>
      !term ||
      [workflow.objective, workflow.workflowId, workflow.state].some((value) =>
        value.toLocaleLowerCase().includes(term),
      ),
  );
  const selectedWorkflow = unlinkedWorkflows.find(
    (workflow) => workflow.workflowId === selectedWorkflowId,
  );
  const hasQueryError = workflowsQuery.isError || projectQuery.isError;
  const isQueryFetching = workflowsQuery.isFetching || projectQuery.isFetching;

  return (
    <Modal title="Link workflow" busy={link.isPending} onClose={onClose}>
      <div className="flex flex-col gap-4">
        {workflowsQuery.isPending || projectQuery.isPending ? (
          <div
            className="flex items-center gap-2 py-6 text-sm text-muted-foreground"
            role="status"
          >
            <Spinner />
            Loading workflow choices…
          </div>
        ) : hasQueryError ? (
          <div className="flex flex-col gap-3">
            <Alert variant="destructive">
              <AlertCircle />
              <AlertTitle>Unable to load workflow choices</AlertTitle>
              {workflowsQuery.isError ? (
                <AlertDescription>
                  Workflows: {messageOf(workflowsQuery.error)}
                </AlertDescription>
              ) : null}
              {projectQuery.isError ? (
                <AlertDescription>
                  Project workflows: {messageOf(projectQuery.error)}
                </AlertDescription>
              ) : null}
            </Alert>
            <div className="flex justify-end">
              <Button
                type="button"
                variant="outline"
                disabled={isQueryFetching}
                onClick={() => {
                  if (workflowsQuery.isError) void workflowsQuery.refetch();
                  if (projectQuery.isError) void projectQuery.refetch();
                }}
              >
                {isQueryFetching ? "Retrying…" : "Try again"}
              </Button>
            </div>
          </div>
        ) : workflows.length === 0 ? (
          <Empty className="min-h-40 border">
            <EmptyHeader>
              <EmptyMedia variant="icon">
                <AlertCircle />
              </EmptyMedia>
              <EmptyTitle>No workflows available</EmptyTitle>
              <EmptyDescription>
                There are no workflows available to link to this project.
              </EmptyDescription>
            </EmptyHeader>
          </Empty>
        ) : unlinkedWorkflows.length === 0 ? (
          <Empty className="min-h-40 border">
            <EmptyHeader>
              <EmptyMedia variant="icon">
                <AlertCircle />
              </EmptyMedia>
              <EmptyTitle>No unlinked workflows</EmptyTitle>
              <EmptyDescription>
                Every available workflow is already linked to this project.
              </EmptyDescription>
            </EmptyHeader>
          </Empty>
        ) : (
          <>
            <div className="flex flex-col gap-2">
              <label className="text-sm font-medium" htmlFor="workflow-search">
                Search workflows
              </label>
              <div className="relative">
                <Search
                  aria-hidden="true"
                  className="absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground"
                />
                <Input
                  id="workflow-search"
                  type="search"
                  value={search}
                  onChange={(event) => {
                    const nextSearch = event.currentTarget.value;
                    const term = nextSearch.trim().toLocaleLowerCase();
                    setSearch(nextSearch);
                    if (
                      selectedWorkflow &&
                      ![
                        selectedWorkflow.objective,
                        selectedWorkflow.workflowId,
                        selectedWorkflow.state,
                      ].some((value) =>
                        value.toLocaleLowerCase().includes(term),
                      )
                    ) {
                      setSelectedWorkflowId("");
                    }
                  }}
                  placeholder="Search by objective, ID, or state"
                  className="pl-8"
                />
              </div>
            </div>
            {filteredWorkflows.length ? (
              <div className="flex flex-col gap-2">
                <label
                  className="text-sm font-medium"
                  htmlFor="workflow-choice"
                >
                  Workflow
                </label>
                <Select
                  value={selectedWorkflowId || null}
                  onValueChange={(value) => setSelectedWorkflowId(value ?? "")}
                >
                  <SelectTrigger id="workflow-choice" className="w-full">
                    <SelectValue placeholder="Choose a workflow" />
                  </SelectTrigger>
                  <SelectContent>
                    {filteredWorkflows.map((workflow) => (
                      <SelectItem
                        key={workflow.workflowId}
                        value={workflow.workflowId}
                      >
                        <span className="min-w-0 flex-1 truncate">
                          {workflow.objective}
                        </span>
                        <span className="max-w-40 truncate text-xs text-muted-foreground">
                          {workflow.workflowId}
                        </span>
                        <span className="text-xs text-muted-foreground">
                          {workflow.state.replaceAll("_", " ")}
                        </span>
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                {selectedWorkflow ? (
                  <p className="break-all text-xs text-muted-foreground">
                    {selectedWorkflow.workflowId}
                  </p>
                ) : null}
              </div>
            ) : (
              <p className="py-3 text-sm text-muted-foreground" role="status">
                No workflows match your search.
              </p>
            )}
          </>
        )}

        <ErrorNotice error={link.error} />
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={link.isPending}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button
            type="button"
            disabled={
              !selectedWorkflow ||
              link.isPending ||
              hasQueryError ||
              isQueryFetching
            }
            onClick={() => {
              if (selectedWorkflow) link.mutate(selectedWorkflow.workflowId);
            }}
          >
            {link.isPending ? (
              <>
                <LoaderCircle
                  data-icon="inline-start"
                  className="animate-spin"
                />
                Linking…
              </>
            ) : (
              "Link workflow"
            )}
          </Button>
        </div>
      </div>
    </Modal>
  );
}
