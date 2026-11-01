import { request, segment } from "../../lib/http";

export type LibraryUpload = {
  name: string;
  path: string;
  textPath: string;
  bytes: number;
  textBytes: number;
  uploadedAt: string;
};

export type LibraryUploadContent = {
  name: string;
  text: string;
};

export type ProjectDocument = {
  root: string;
  rootName: string;
  path: string;
  name: string;
  bytes: number;
  modifiedAt: string;
};
export const documentKey = (document: ProjectDocument) =>
  JSON.stringify([document.root, document.path]);

export type ProjectDocumentContent = {
  root: string;
  path: string;
  text: string;
};
export type ProjectDocuments = {
  items: ProjectDocument[];
  warnings: string[];
  truncated: boolean;
};

export const libraryKeys = {
  documents: (projectId: string) =>
    ["projects", projectId, "library", "documents"] as const,
  documentContent: (projectId: string, root: string, path: string) =>
    ["projects", projectId, "library", "document", root, path] as const,
  uploads: (projectId: string) =>
    ["projects", projectId, "library", "uploads"] as const,
  uploadContent: (projectId: string, name: string) =>
    ["projects", projectId, "library", "uploads", name, "content"] as const,
};

export const libraryApi = {
  documents: (projectId: string, signal?: AbortSignal) =>
    request<ProjectDocuments>(
      `/api/projects/${segment(projectId)}/library/documents`,
      { signal },
    ),
  documentContent: (
    projectId: string,
    root: string,
    path: string,
    signal?: AbortSignal,
  ) =>
    request<ProjectDocumentContent>(
      `/api/projects/${segment(projectId)}/library/documents/text?${new URLSearchParams({ root, path })}`,
      { signal },
    ),
  uploads: (projectId: string, signal?: AbortSignal) =>
    request<{ items: LibraryUpload[] }>(
      `/api/projects/${segment(projectId)}/library/uploads`,
      { signal },
    ),
  uploadContent: (projectId: string, name: string, signal?: AbortSignal) =>
    request<LibraryUploadContent>(
      `/api/projects/${segment(projectId)}/library/uploads/${segment(name)}/text`,
      { signal },
    ),
};
