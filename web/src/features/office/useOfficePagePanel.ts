import { useCallback, useState } from "react";
import { officeLinkPageId } from "./officeModel";

/**
 * Which Office page a Space shows beside its conversation, and the link
 * handler that opens one (docs/features/office.md, A page beside a Space
 * conversation). A page opened in one `scope` (a Build Session) is not shown
 * in another.
 */
export function useOfficePagePanel(scope?: string) {
  const [opened, setOpened] = useState<{
    id: string;
    scope?: string;
  } | null>(null);
  const openLink = useCallback(
    (href: string) => {
      const id = officeLinkPageId(href);
      if (id) setOpened({ id, scope });
      return Boolean(id);
    },
    [scope],
  );
  return {
    pageId: opened && opened.scope === scope ? opened.id : null,
    openLink,
    close: () => setOpened(null),
  };
}
