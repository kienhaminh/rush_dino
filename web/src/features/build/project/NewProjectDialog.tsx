import { useId, useMemo, useRef, useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowUp, Check, Folder, FolderGit2, Home } from "lucide-react";
import { ErrorNotice } from "@/components/AsyncContent";
import { Modal } from "@/components/Modal";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldDescription,
  FieldError,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  buildApi,
  buildKeys,
  isGithubUrl,
  type CreateBuildRepoInput,
} from "../api";
import { repoNameFromPath } from "../buildMeta";

type ProjectSourceMode = "folder" | "github";

function derivedGithubName(url: string): string {
  const cleaned = url
    .trim()
    .replace(/\/+$/, "")
    .replace(/\.git$/, "");
  const parts = cleaned.split("/");
  return parts[parts.length - 1] || "";
}

export function NewProjectDialog({
  creating,
  onClose,
  onCreate,
}: {
  creating: boolean;
  onClose: () => void;
  onCreate: (input: CreateBuildRepoInput) => Promise<unknown>;
}) {
  const nameId = useId();
  const pathId = useId();
  const pathErrorId = useId();
  const urlId = useId();
  const urlErrorId = useId();
  const cloneId = useId();

  const pathInputRef = useRef<HTMLInputElement>(null);
  const urlInputRef = useRef<HTMLInputElement>(null);

  const [mode, setMode] = useState<ProjectSourceMode>("folder");
  const [name, setName] = useState("");
  const [folderPath, setFolderPath] = useState("");
  const [browsePath, setBrowsePath] = useState<string | undefined>(undefined);
  const [folderFilter, setFolderFilter] = useState("");
  const [githubUrl, setGithubUrl] = useState("");
  const [cloneInto, setCloneInto] = useState("");
  const [validationError, setValidationError] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<unknown>(null);

  const foldersQuery = useQuery({
    queryKey: buildKeys.folders(browsePath),
    queryFn: ({ signal }) => buildApi.browseFolders(browsePath, signal),
    enabled: mode === "folder",
    retry: false,
  });

  const filteredEntries = useMemo(() => {
    const entries = foldersQuery.data?.entries ?? [];
    const term = folderFilter.trim().toLowerCase();
    if (!term) return entries;
    return entries.filter((entry) => entry.name.toLowerCase().includes(term));
  }, [foldersQuery.data?.entries, folderFilter]);

  const suggestedName = useMemo(() => {
    if (mode === "folder") {
      return folderPath.trim() ? repoNameFromPath(folderPath.trim()) : "";
    }
    return isGithubUrl(githubUrl) ? derivedGithubName(githubUrl) : "";
  }, [mode, folderPath, githubUrl]);

  const canSubmit =
    mode === "folder" ? Boolean(folderPath.trim()) : Boolean(githubUrl.trim());

  async function handleSubmit(event: FormEvent) {
    event.preventDefault();
    setSubmitError(null);
    const trimmedName = name.trim() || undefined;

    if (mode === "folder") {
      const trimmedPath = folderPath.trim();
      if (!trimmedPath) {
        setValidationError("Choose a local folder from your machine.");
        pathInputRef.current?.focus();
        return;
      }
      setValidationError(null);
      try {
        await onCreate({ path: trimmedPath, name: trimmedName });
      } catch (error) {
        setSubmitError(error);
      }
      return;
    }

    const trimmedUrl = githubUrl.trim();
    if (!trimmedUrl) {
      setValidationError("Enter a GitHub repository URL.");
      urlInputRef.current?.focus();
      return;
    }
    setValidationError(null);
    try {
      await onCreate({
        url: trimmedUrl,
        cloneInto: cloneInto.trim() || undefined,
        name: trimmedName,
      });
    } catch (error) {
      setSubmitError(error);
    }
  }

  function openFolder(nextPath: string | undefined) {
    setBrowsePath(nextPath);
    setFolderFilter("");
  }

  function chooseFolder(nextPath: string) {
    setFolderPath(nextPath);
    setValidationError(null);
    setSubmitError(null);
  }

  const folderData = foldersQuery.data;

  return (
    <Modal
      title="New project"
      onClose={onClose}
      busy={creating}
      footer={
        <div className="flex items-center justify-end gap-2">
          <Button
            type="button"
            size="sm"
            variant="ghost"
            disabled={creating}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button
            type="submit"
            form="build-new-project"
            size="sm"
            disabled={creating || !canSubmit}
          >
            {creating && mode === "github"
              ? "Cloning…"
              : creating
                ? "Saving…"
                : "Save project"}
          </Button>
        </div>
      }
    >
      <form
        id="build-new-project"
        onSubmit={(event) => void handleSubmit(event)}
        className="flex flex-col gap-4"
        noValidate
      >
        <ErrorNotice error={submitError} />

        <Field>
          <FieldLabel htmlFor={nameId}>Project name</FieldLabel>
          <Input
            id={nameId}
            name="projectName"
            placeholder={
              suggestedName
                ? `${suggestedName} (from folder)`
                : "Display name (optional)"
            }
            value={name}
            onChange={(event) => {
              setName(event.target.value);
              if (submitError) setSubmitError(null);
            }}
          />
          <FieldDescription>
            Leave blank to use the selected folder or repository name.
          </FieldDescription>
        </Field>

        <Tabs
          value={mode}
          onValueChange={(value) => {
            if (value === "folder" || value === "github") {
              setMode(value);
              setValidationError(null);
              setSubmitError(null);
            }
          }}
        >
          <TabsList>
            <TabsTrigger value="folder">Local folder</TabsTrigger>
            <TabsTrigger value="github">GitHub URL</TabsTrigger>
          </TabsList>
        </Tabs>

        {mode === "folder" ? (
          <div className="flex flex-col gap-3">
            <Field data-invalid={validationError ? "true" : undefined}>
              <FieldLabel htmlFor={pathId}>Selected folder</FieldLabel>
              <Input
                ref={pathInputRef}
                id={pathId}
                name="folderPath"
                autoCorrect="off"
                autoCapitalize="none"
                spellCheck={false}
                placeholder="/path/to/your/project"
                value={folderPath}
                aria-invalid={Boolean(validationError) || undefined}
                aria-describedby={validationError ? pathErrorId : undefined}
                onChange={(event) => {
                  setFolderPath(event.target.value);
                  if (validationError) setValidationError(null);
                  if (submitError) setSubmitError(null);
                }}
              />
              {validationError && (
                <FieldError id={pathErrorId}>{validationError}</FieldError>
              )}
            </Field>

            <section
              aria-label="Browse machine folders"
              className="flex flex-col gap-2 rounded-xl border border-hair-strong bg-item p-3"
            >
              <div className="flex items-center gap-1.5">
                <Button
                  type="button"
                  size="icon-sm"
                  variant="outline"
                  aria-label="Home folder"
                  title="Home folder"
                  disabled={!folderData?.homePath}
                  onClick={() => openFolder(folderData?.homePath ?? undefined)}
                >
                  <Home />
                </Button>
                <Button
                  type="button"
                  size="icon-sm"
                  variant="outline"
                  aria-label="Parent folder"
                  title="Parent folder"
                  disabled={!folderData?.parentPath}
                  onClick={() =>
                    openFolder(folderData?.parentPath ?? undefined)
                  }
                >
                  <ArrowUp />
                </Button>
                <span
                  className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground"
                  title={folderData?.currentPath ?? ""}
                >
                  {folderData?.currentPath ?? "Loading folders…"}
                </span>
                <Button
                  type="button"
                  size="xs"
                  variant="secondary"
                  disabled={!folderData?.canSelectCurrent}
                  onClick={() => {
                    if (folderData?.currentPath) {
                      chooseFolder(folderData.currentPath);
                    }
                  }}
                >
                  Use this folder
                </Button>
              </div>

              <Input
                type="search"
                aria-label="Filter folders"
                placeholder="Filter folders…"
                value={folderFilter}
                onChange={(event) => setFolderFilter(event.target.value)}
              />

              <ErrorNotice error={foldersQuery.error} />

              {folderData && !folderData.canSelectCurrent ? (
                <p className="text-xs text-subtle-foreground">
                  Open a project subfolder inside your home directory to select
                  it.
                </p>
              ) : null}

              <ScrollArea className="max-h-56">
                {foldersQuery.isPending ? (
                  <p className="px-2 py-3 text-xs text-muted-foreground">
                    Loading folders…
                  </p>
                ) : filteredEntries.length === 0 ? (
                  <p className="px-2 py-3 text-xs text-muted-foreground">
                    {folderFilter.trim()
                      ? "No matching folders."
                      : "No subfolders here."}
                  </p>
                ) : (
                  <ul className="flex flex-col gap-0.5 pr-2">
                    {filteredEntries.map((entry) => {
                      const selected = folderPath.trim() === entry.path;
                      return (
                        <li
                          key={entry.path}
                          className="flex items-center gap-1.5"
                        >
                          <button
                            type="button"
                            onClick={() => openFolder(entry.path)}
                            className="flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm transition-colors duration-(--motion-press) outline-none hover:bg-muted focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
                          >
                            {entry.isGitRepo ? (
                              <FolderGit2
                                className="size-4 shrink-0 text-icon"
                                strokeWidth={1.75}
                                aria-hidden="true"
                              />
                            ) : (
                              <Folder
                                className="size-4 shrink-0 text-icon"
                                strokeWidth={1.75}
                                aria-hidden="true"
                              />
                            )}
                            <span className="min-w-0 flex-1 truncate">
                              {entry.name}
                            </span>
                            {entry.isGitRepo ? (
                              <Badge variant="outline">git</Badge>
                            ) : null}
                          </button>
                          <Button
                            type="button"
                            size="xs"
                            variant={selected ? "secondary" : "ghost"}
                            disabled={!entry.selectable}
                            aria-label={`Select ${entry.name}`}
                            onClick={() => chooseFolder(entry.path)}
                          >
                            {selected ? (
                              <>
                                <Check aria-hidden="true" />
                                Selected
                              </>
                            ) : (
                              "Select"
                            )}
                          </Button>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </ScrollArea>
            </section>
          </div>
        ) : (
          <div className="flex flex-col gap-3">
            <Field data-invalid={validationError ? "true" : undefined}>
              <FieldLabel htmlFor={urlId}>GitHub repository URL</FieldLabel>
              <Input
                ref={urlInputRef}
                id={urlId}
                name="githubUrl"
                autoCorrect="off"
                autoCapitalize="none"
                spellCheck={false}
                placeholder="https://github.com/owner/repo"
                value={githubUrl}
                aria-invalid={Boolean(validationError) || undefined}
                aria-describedby={validationError ? urlErrorId : undefined}
                onChange={(event) => {
                  setGithubUrl(event.target.value);
                  if (validationError) setValidationError(null);
                  if (submitError) setSubmitError(null);
                }}
              />
              {validationError && (
                <FieldError id={urlErrorId}>{validationError}</FieldError>
              )}
            </Field>
            <Field>
              <FieldLabel htmlFor={cloneId}>Clone into</FieldLabel>
              <Input
                id={cloneId}
                name="cloneInto"
                autoCorrect="off"
                autoCapitalize="none"
                spellCheck={false}
                placeholder="~/RushDino/<repo> (default)"
                value={cloneInto}
                onChange={(event) => {
                  setCloneInto(event.target.value);
                  if (submitError) setSubmitError(null);
                }}
              />
            </Field>
          </div>
        )}
      </form>
    </Modal>
  );
}
