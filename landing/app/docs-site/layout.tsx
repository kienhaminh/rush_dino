import type { ReactNode } from "react";
import { DocsShell } from "@/components/docs/docs-shell";
import { getDocsSearchIndex, getDocsTabs } from "@/lib/docs";

export default function DocsSiteLayout({ children }: { children: ReactNode }) {
  const tabs = getDocsTabs();
  const searchIndex = getDocsSearchIndex();

  return (
    <DocsShell tabs={tabs} searchIndex={searchIndex} basePath="">
      {children}
    </DocsShell>
  );
}
