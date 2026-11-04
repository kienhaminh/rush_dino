import type { ReactNode } from "react";
import { ChevronDown } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { WorkflowPopup } from "./WorkflowPopup";

export type HubTab = "workflows" | "node" | "criteria";

type WorkflowInspectorProps = {
  open: boolean;
  activeTab: HubTab;
  onTabChange: (tab: HubTab) => void;
  onToggle: () => void;
  runCount: number;
  /** Names the first tab; a saved Workflow lists the Tasks that use it. */
  runsLabel?: string;
  criteriaCount: string;
  summary: { title: string; meta: string; status: ReactNode; timer?: string };
  workflows: ReactNode;
  node: ReactNode;
  criteria: ReactNode;
};

export function WorkflowInspector({
  open,
  activeTab,
  onTabChange,
  onToggle,
  runCount,
  runsLabel = "Runs",
  criteriaCount,
  summary,
  workflows,
  node,
  criteria,
}: WorkflowInspectorProps) {
  return (
    <WorkflowPopup open={open}>
      <Tabs
        className="min-h-0 flex-1"
        spacing="none"
        value={activeTab}
        onValueChange={(value) => {
          if (value === "workflows" || value === "node" || value === "criteria")
            onTabChange(value);
        }}
      >
        <div className="workflow-hub-header">
          {open ? (
            <div className="workflow-hub-tabs">
              <TabsList activateOnFocus aria-label="Workflow detail views">
                <TabsTrigger value="workflows">
                  {runsLabel} <b>{runCount}</b>
                </TabsTrigger>
                <TabsTrigger value="node">Node</TabsTrigger>
                <TabsTrigger value="criteria">
                  Criteria <b>{criteriaCount}</b>
                </TabsTrigger>
              </TabsList>
            </div>
          ) : (
            <div className="workflow-hub-summary">
              <div className="wd-nm">
                <h3 title={summary.title}>{summary.title}</h3>
                <p>{summary.meta}</p>
              </div>
              <div className="wd-right">
                {summary.status}
                {summary.timer ? (
                  <span className="wd-tm">{summary.timer}</span>
                ) : null}
              </div>
            </div>
          )}
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={
              open ? "Collapse workflow details" : "Expand workflow details"
            }
            aria-expanded={open}
            onClick={onToggle}
          >
            <ChevronDown aria-hidden="true" />
          </Button>
        </div>
        <div
          className="workflow-inspector-content"
          inert={!open}
          aria-hidden={!open}
        >
          <ScrollArea
            className="min-h-0 flex-1 overflow-hidden"
            viewportProps={{
              className: "px-3.5 pt-3.5 pb-4",
              tabIndex: 0,
              "aria-label": "Workflow detail content",
            }}
          >
            <TabsContent value="workflows">{workflows}</TabsContent>
            <TabsContent value="node">{node}</TabsContent>
            <TabsContent value="criteria">{criteria}</TabsContent>
          </ScrollArea>
        </div>
      </Tabs>
    </WorkflowPopup>
  );
}
