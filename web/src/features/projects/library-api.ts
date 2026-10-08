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

export const libraryKeys = {
  uploads: (projectId: string) =>
    ["projects", projectId, "library", "uploads"] as const,
  uploadContent: (projectId: string, name: string) =>
    ["projects", projectId, "library", "uploads", name, "content"] as const,
};

export const libraryApi = {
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
