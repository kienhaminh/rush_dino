import { useState } from "react";
import type { UseQueryResult } from "@tanstack/react-query";
import { ChevronRight, FileText, Folder } from "lucide-react";
import { Button, buttonVariants } from "@/components/ui/button";
import { ErrorNotice } from "../../components/AsyncContent";
import { DocumentMarkdown } from "./DocumentMarkdown";
import {
  documentKey,
  type ProjectDocument,
  type ProjectDocumentContent,
} from "./library-api";

type Branch = {
  name: string;
  folders: Map<string, Branch>;
  documents: ProjectDocument[];
  count: number;
};

function buildTree(documents: ProjectDocument[]) {
  const roots = new Map<string, Branch>();
  for (const document of documents) {
    let branch: Branch = roots.get(document.root) ?? {
      name: document.rootName,
      folders: new Map(),
      documents: [],
      count: 0,
    };
    roots.set(document.root, branch);
    branch.count++;
    for (const part of document.path.split("/").slice(0, -1)) {
      let child: Branch | undefined = branch.folders.get(part);
      if (!child) {
        child = { name: part, folders: new Map(), documents: [], count: 0 };
        branch.folders.set(part, child);
      }
      child.count++;
      branch = child;
    }
    branch.documents.push(document);
  }
  return roots;
}

export function ProjectDocumentTree({
  documents,
  pending,
  selected,
  forceOpen,
  onSelect,
}: {
  documents: ProjectDocument[];
  pending: boolean;
  selected: string | null;
  forceOpen: boolean;
  onSelect: (document: ProjectDocument) => void;
}) {
  if (pending && !documents.length)
    return (
      <li className="project-library-tree-placeholder" role="status">
        Scanning project Markdown…
      </li>
    );
  return [...buildTree(documents)].map(([root, branch]) => (
    <DocumentBranch
      key={root}
      branch={branch}
      selected={selected}
      forceOpen={forceOpen}
      initialOpen
      onSelect={onSelect}
    />
  ));
}

function DocumentBranch({
  branch,
  selected,
  forceOpen,
  initialOpen = false,
  onSelect,
}: {
  branch: Branch;
  selected: string | null;
  forceOpen: boolean;
  initialOpen?: boolean;
  onSelect: (document: ProjectDocument) => void;
}) {
  const [open, setOpen] = useState(initialOpen);
  return (
    <li>
      <details
        className="project-library-tree-folder"
        open={open || forceOpen}
        onToggle={(event) => {
          if (!forceOpen) setOpen(event.currentTarget.open);
        }}
      >
        <summary
          data-slot="button"
          className={buttonVariants({ variant: "ghost" })}
          aria-label={`Project folder ${branch.name}`}
          onClick={(event) => {
            if (forceOpen) event.preventDefault();
          }}
        >
          <ChevronRight
            aria-hidden="true"
            className="project-library-tree-chevron"
          />
          <Folder
            aria-hidden="true"
            className="project-library-tree-folder-icon"
          />
          <span className="project-library-tree-name">{branch.name}</span>
          <span className="project-library-tree-count">{branch.count}</span>
        </summary>
        <ul className="project-library-tree-children">
          {[...branch.folders]
            .sort(([a], [b]) => a.localeCompare(b))
            .map(([name, child]) => (
              <DocumentBranch
                key={name}
                branch={child}
                selected={selected}
                forceOpen={forceOpen}
                onSelect={onSelect}
              />
            ))}
          {[...branch.documents]
            .sort((a, b) => a.name.localeCompare(b.name))
            .map((document) => (
              <li key={documentKey(document)}>
                <Button
                  type="button"
                  variant="ghost"
                  aria-label={`Read project document ${document.path}`}
                  aria-pressed={selected === documentKey(document)}
                  title={document.path}
                  className={`project-library-row is-document${selected === documentKey(document) ? " is-selected" : ""}`}
                  onClick={() => onSelect(document)}
                >
                  <FileText
                    aria-hidden="true"
                    className="project-library-row-icon"
                  />
                  <span className="project-library-row-copy">
                    <span className="project-library-row-title">
                      {document.name}
                    </span>
                  </span>
                </Button>
              </li>
            ))}
        </ul>
      </details>
    </li>
  );
}

export function ProjectDocumentReader({
  document,
  documents,
  query,
  pendingList,
  onSelectDocument,
  onUnsupportedLocalLink,
}: {
  document: ProjectDocument | null;
  documents: ProjectDocument[];
  query: UseQueryResult<ProjectDocumentContent>;
  pendingList: boolean;
  onSelectDocument: (document: ProjectDocument) => void;
  onUnsupportedLocalLink: (message: string) => void;
}) {
  return (
    <article
      className="project-library-upload-reader project-file-reader"
      aria-label={document?.path ?? "Project document"}
    >
      <div className="project-library-upload-content">
        {pendingList || (document && query.isPending) ? (
          <p role="status">Loading document…</p>
        ) : !document ? (
          <p role="status">
            This document is no longer in the scan. Select another file or
            refresh the Library.
          </p>
        ) : query.isError ? (
          <>
            <ErrorNotice error={query.error} />
            <Button variant="outline" onClick={() => void query.refetch()}>
              Try again
            </Button>
          </>
        ) : query.data?.text ? (
          <DocumentMarkdown
            content={query.data.text}
            projectLinkContext={
              document
                ? {
                    document,
                    documents,
                    onSelectDocument,
                    onUnsupportedLocalLink,
                  }
                : undefined
            }
          />
        ) : (
          <p className="text-muted-foreground">This document is empty.</p>
        )}
      </div>
    </article>
  );
}
