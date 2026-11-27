import type { ConversationUpdates, Run } from "../chat/api";
import { request, segment } from "@/lib/http";

export type OfficeSection = "team" | "private";

export type PageStatus = "not_started" | "in_progress" | "in_review" | "done";

export interface PageProperties {
  status?: PageStatus;
  owner?: string;
  reviewer?: string;
  tags?: string[];
  shipDate?: string;
}

export type BlockType = "paragraph" | "heading" | "todo" | "callout" | "table";

export interface TableColumn {
  id: string;
  name: string;
}

export interface TableRow {
  id: string;
  cells: Record<string, string>;
}

export interface TableBlock {
  name: string;
  columns: TableColumn[];
  rows: TableRow[];
  view: "table" | "board";
  groupBy?: string;
}

export interface Block {
  id: string;
  type: BlockType;
  text: string;
  checked?: boolean;
  table?: TableBlock;
}

export interface PageSummary {
  id: string;
  parentId: string | null;
  section: OfficeSection;
  title: string;
  trashed: boolean;
  /** The bot that wrote the page; null for the operator. */
  createdBy: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface Page extends PageSummary {
  properties: PageProperties;
  blocks: Block[];
  conversationId: string | null;
}

export interface NewPageInput {
  title?: string;
  section?: OfficeSection;
  parentId?: string;
}

export interface PagePatch {
  title?: string;
  properties?: PageProperties;
  blocks?: Block[];
  trashed?: boolean;
}

export interface AskInput {
  message: string;
  steering?: { runId: string; requestId: string };
}

export const officeKeys = {
  all: ["spaces", "office"] as const,
  pages: () => ["spaces", "office", "pages"] as const,
  page: (id: string) => ["spaces", "office", "page", id] as const,
  conversation: (conversationId: string) =>
    ["conversations", conversationId, "updates"] as const,
};

export const officeApi = {
  listPages(): Promise<{ items: PageSummary[] }> {
    return request("/api/spaces/office/pages");
  },

  createPage(input: NewPageInput): Promise<Page> {
    return request("/api/spaces/office/pages", { method: "POST", body: input });
  },

  getPage(id: string): Promise<Page> {
    return request(`/api/spaces/office/pages/${segment(id)}`);
  },

  updatePage(id: string, patch: PagePatch): Promise<Page> {
    return request(`/api/spaces/office/pages/${segment(id)}`, {
      method: "PATCH",
      body: patch,
    });
  },

  deletePage(id: string): Promise<{ deleted: boolean; id: string }> {
    return request(`/api/spaces/office/pages/${segment(id)}`, {
      method: "DELETE",
    });
  },

  ask(id: string, input: AskInput): Promise<{ page: Page; run: Run }> {
    return request(`/api/spaces/office/pages/${segment(id)}/messages`, {
      method: "POST",
      body: input,
    });
  },

  conversationUpdates(conversationId: string): Promise<ConversationUpdates> {
    return request(`/api/conversations/${segment(conversationId)}/updates`);
  },
};
