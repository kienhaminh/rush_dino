import type { ReactNode } from "react";

type WorkflowPopupProps = {
  open: boolean;
  children: ReactNode;
  header: ReactNode;
};

export function WorkflowPopup({ open, children, header }: WorkflowPopupProps) {
  return (
    <section
      className={`workflow-hub${open ? "" : " collapsed"}`}
      aria-label="Workflow details"
      onPointerDown={(event) => event.stopPropagation()}
      onPointerMove={(event) => event.stopPropagation()}
      onPointerUp={(event) => event.stopPropagation()}
      onPointerCancel={(event) => event.stopPropagation()}
      onClick={(event) => event.stopPropagation()}
      onDoubleClick={(event) => event.stopPropagation()}
      onContextMenu={(event) => event.stopPropagation()}
      onWheel={(event) => event.stopPropagation()}
      onKeyDown={(event) => event.stopPropagation()}
    >
      <div className="workflow-hub-header">{header}</div>
      {children}
    </section>
  );
}
