import type { ReactNode } from "react";
import { docsLayout } from "@/components/docs/docs-route";

export default function DocsSiteLayout({ children }: { children: ReactNode }) {
  return docsLayout(children, "");
}
