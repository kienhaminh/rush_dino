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
  executionCount: number;
  criteriaCount: number;
  workflows: ReactNode;
  node: ReactNode;
  criteria: ReactNode;
};

export function WorkflowInspector({
  open,
  activeTab,
  onTabChange,
  onToggle,
  executionCount,
  criteriaCount,
  workflows,
  node,
  criteria,
}: WorkflowInspectorProps) {
  return (
    <WorkflowPopup
      open={open}
      header={
        <>
          <span className="workflow-inspector-title">Workflow details</span>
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
        </>
      }
    >
      <div
        className="workflow-inspector-content"
        inert={!open}
        aria-hidden={!open}
      >
        <Tabs
          className="min-h-0 flex-1"
          spacing="none"
          value={activeTab}
          onValueChange={(value) => {
            if (
              value === "workflows" ||
              value === "node" ||
              value === "criteria"
            )
              onTabChange(value);
          }}
        >
          <TabsList
            activateOnFocus
            className="mx-3 mt-2 mb-3 w-auto self-stretch"
            aria-label="Workflow detail views"
          >
            <TabsTrigger value="workflows">
              Executions <span>{executionCount}</span>
            </TabsTrigger>
            <TabsTrigger value="node">Node</TabsTrigger>
            <TabsTrigger value="criteria">
              Criteria <span>{criteriaCount}</span>
            </TabsTrigger>
          </TabsList>
          <ScrollArea
            className="min-h-0 flex-1 overflow-hidden"
            viewportProps={{
              className: "px-4 pt-0.5 pb-6",
              tabIndex: 0,
              "aria-label": "Workflow detail content",
            }}
          >
            <TabsContent value="workflows">{workflows}</TabsContent>
            <TabsContent value="node">{node}</TabsContent>
            <TabsContent value="criteria">{criteria}</TabsContent>
          </ScrollArea>
        </Tabs>
      </div>
    </WorkflowPopup>
  );
}
