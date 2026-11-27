import type { ConversationUpdates, Run } from "../chat/api";
import { request, segment } from "@/lib/http";

export type FrameKind = "svg" | "html";

export interface DesignFile {
  id: string;
  name: string;
  path: string;
  conversationId: string;
  missionId: string;
  createdAt: string;
  updatedAt: string;
}

export interface DesignFrame {
  /** Relative to the design file's folder: `<file>` or `<page>/<file>`. */
  path: string;
  page: string;
  name: string;
  kind: FrameKind;
  bytes: number;
  modifiedAt?: string | null;
}

export interface DesignPage {
  /** The page's subfolder; empty for the root page `Frames`. Unique. */
  folder: string;
  name: string;
  frames: DesignFrame[];
}

export interface DesignFileDetail {
  file: DesignFile;
  pages: DesignPage[];
  /** Why the folder cannot be read now (moved, removed, refused). */
  folderError?: string | null;
}

export interface SendDesignMessageInput {
  message: string;
  page?: string;
  frame?: string;
  steering?: { runId: string };
}

/** Frames over this size are listed but never drawn (docs/features/space-design.md). */
export const MAX_FRAME_BYTES = 2 * 1024 * 1024;

export const designKeys = {
  all: ["spaces", "design"] as const,
  files: () => ["spaces", "design", "files"] as const,
  file: (id: string) => ["spaces", "design", "file", id] as const,
  frame: (
    id: string,
    path: string,
    modifiedAt: string | null | undefined,
    bytes: number,
  ) =>
    ["spaces", "design", "frame", id, path, modifiedAt ?? "", bytes] as const,
  conversation: (conversationId: string) =>
    ["conversations", conversationId, "updates"] as const,
};

export const designApi = {
  listFiles(): Promise<{ items: DesignFile[] }> {
    return request("/api/spaces/design/files");
  },
  registerFile(input: { path: string; name?: string }): Promise<DesignFile> {
    return request("/api/spaces/design/files", { method: "POST", body: input });
  },
  getFile(id: string): Promise<DesignFileDetail> {
    return request(`/api/spaces/design/files/${segment(id)}`);
  },
  getFrame(
    id: string,
    path: string,
  ): Promise<{ frame: DesignFrame; content: string }> {
    return request(
      `/api/spaces/design/files/${segment(id)}/frame?path=${encodeURIComponent(path)}`,
    );
  },
  sendMessage(
    id: string,
    input: SendDesignMessageInput,
  ): Promise<{ file: DesignFile; run: Run }> {
    return request(`/api/spaces/design/files/${segment(id)}/messages`, {
      method: "POST",
      body: input,
    });
  },
  listConversationUpdates(
    conversationId: string,
  ): Promise<ConversationUpdates> {
    return request(`/api/conversations/${segment(conversationId)}/updates`);
  },
};
