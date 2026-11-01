import { createContext, useContext, useId, type ReactNode } from "react";
import {
  createLibrary,
  defineAction,
  defineComponent,
  useStateField,
  useTriggerAction,
} from "@openuidev/react-lang";
import { z } from "zod/v4";
import { Table2Icon } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Empty,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  EmptyDescription,
} from "@/components/ui/empty";
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type { PanelAction, PanelBinding, PanelDocument } from "./types";
import { panelActionRegistry, panelRegistry } from "./registry";

type PanelRuntime = { panel: PanelDocument };
const PanelRuntimeContext = createContext<PanelRuntime | null>(null);

export function PanelRuntimeProvider({
  panel,
  children,
}: {
  panel: PanelDocument;
  children: ReactNode;
}) {
  return (
    <PanelRuntimeContext.Provider value={{ panel }}>
      {children}
    </PanelRuntimeContext.Provider>
  );
}

function usePanelRuntime(): PanelRuntime {
  const runtime = useContext(PanelRuntimeContext);
  if (!runtime) throw new Error("Panel renderer context is unavailable");
  return runtime;
}

function bindingFor(panel: PanelDocument, name: string): PanelBinding {
  const binding = panel.dataBindings[name];
  if (!binding) throw new Error("Panel refers to a missing data binding");
  return binding;
}

function actionFor(panel: PanelDocument, bindingName: string, rowId: string) {
  return panel.actions.find(
    (action) => action.id === `${bindingName}:${rowId}`,
  );
}

const Panel = defineComponent({
  name: panelRegistry.Panel.name,
  description: panelRegistry.Panel.description,
  props: z.object({
    children: z.array(
      z.union([
        z.lazy(() => Text.ref),
        z.lazy(() => Metrics.ref),
        z.lazy(() => DataTable.ref),
        z.lazy(() => BarChart.ref),
        z.lazy(() => Checklist.ref),
        z.lazy(() => TaskOverview.ref),
        z.lazy(() => ProjectOverview.ref),
        z.lazy(() => WorkflowStatus.ref),
        z.lazy(() => ReviewList.ref),
      ]),
    ),
  }),
  component: ({ props, renderNode }) => (
    <article className="panel-content">
      <h1 className="sr-only">Interactive snapshot</h1>
      {renderNode(props.children)}
    </article>
  ),
});

const Text = defineComponent({
  name: panelRegistry.Text.name,
  description: panelRegistry.Text.description,
  props: z.object({ text: z.string() }),
  component: ({ props }) => <p className="panel-text">{props.text}</p>,
});

function MetricsView({ props }: { props: { dataRef: string } }) {
  const { panel } = usePanelRuntime();
  const binding = bindingFor(panel, props.dataRef);
  return (
    <section className="panel-section" aria-label={`${binding.title} summary`}>
      <h2>{binding.title}</h2>
      {binding.counts.length ? (
        <dl className="panel-metrics">
          {binding.counts.map((count) => (
            <div key={count.label}>
              <dt>{count.label}</dt>
              <dd>{count.value}</dd>
            </div>
          ))}
        </dl>
      ) : (
        <p className="panel-muted">No snapshot counts are available.</p>
      )}
    </section>
  );
}

const Metrics = defineComponent({
  name: panelRegistry.Metrics.name,
  description: panelRegistry.Metrics.description,
  props: z.object({ dataRef: z.string() }),
  component: MetricsView,
});

const OpenEntity = defineAction({
  name: panelActionRegistry.OpenEntity.name,
  description: panelActionRegistry.OpenEntity.description,
  params: z.object({ actionId: z.string() }),
});

function OpenRowButton({ action }: { action: PanelAction | undefined }) {
  const trigger = useTriggerAction();
  if (!action) return null;
  return (
    <Button
      variant="outline"
      size="lg"
      type="button"
      aria-label={`Open ${action.label}`}
      onClick={() =>
        void trigger(action.label, undefined, {
          steps: [
            {
              type: "custom_action",
              name: "OpenEntity",
              params: { actionId: action.id },
            },
          ],
        })
      }
    >
      Open
    </Button>
  );
}

function DataTableView({ props }: { props: { dataRef: string } }) {
  const { panel } = usePanelRuntime();
  const controlId = useId();
  const binding = bindingFor(panel, props.dataRef);
  const filter = useStateField<string>("$filter", "all");
  const sort = useStateField<"name" | "status">("$sort", "name");
  const statuses = Array.from(
    new Set(
      Object.values(panel.dataBindings).flatMap((item) =>
        item.rows.map((row) => row.status),
      ),
    ),
  );
  const visibleRows = [...binding.rows]
    .filter((row) => filter.value === "all" || row.status === filter.value)
    .sort((left, right) =>
      (sort.value === "status" ? left.status : left.label).localeCompare(
        sort.value === "status" ? right.status : right.label,
      ),
    );
  return (
    <section className="panel-section">
      <div className="panel-section-heading">
        <h2>{binding.title}</h2>
        <Badge variant="secondary">{visibleRows.length} shown</Badge>
      </div>
      <FieldGroup>
        <div className="panel-controls">
          <Field>
            <FieldLabel htmlFor={`${controlId}-filter`}>
              Filter status
            </FieldLabel>
            <Select
              items={[
                { value: "all", label: "All statuses" },
                ...statuses.map((status) => ({ value: status, label: status })),
              ]}
              value={filter.value ?? "all"}
              onValueChange={(value) => filter.setValue(value ?? "all")}
            >
              <SelectTrigger
                size="sm"
                id={`${controlId}-filter`}
                aria-label={`Filter ${binding.title} by status`}
                className="w-full"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup>
                  {[
                    { value: "all", label: "All statuses" },
                    ...statuses.map((status) => ({
                      value: status,
                      label: status,
                    })),
                  ].map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </Field>
          <Field>
            <FieldLabel htmlFor={`${controlId}-sort`}>Sort by</FieldLabel>
            <Select
              items={[
                { value: "name", label: "Name" },
                { value: "status", label: "Status" },
              ]}
              value={sort.value ?? "name"}
              onValueChange={(value) => {
                if (value != null) sort.setValue(value as "name" | "status");
              }}
            >
              <SelectTrigger
                size="sm"
                id={`${controlId}-sort`}
                aria-label={`Sort ${binding.title}`}
                className="w-full"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup>
                  {[
                    { value: "name", label: "Name" },
                    { value: "status", label: "Status" },
                  ].map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </Field>
        </div>
      </FieldGroup>
      {visibleRows.length ? (
        <div className="panel-table-wrap">
          <Table>
            <TableCaption className="sr-only">{binding.title}</TableCaption>
            <TableHeader>
              <TableRow>
                <TableHead scope="col">Name</TableHead>
                <TableHead scope="col">Status</TableHead>
                <TableHead scope="col">
                  <span className="sr-only">Action</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {visibleRows.map((row) => (
                <TableRow key={row.id}>
                  <TableHead scope="row">{row.label}</TableHead>
                  <TableCell>{row.status}</TableCell>
                  <TableCell>
                    <OpenRowButton
                      action={actionFor(panel, props.dataRef, row.id)}
                    />
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      ) : (
        <Empty>
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <Table2Icon />
            </EmptyMedia>
            <EmptyTitle>No matching rows</EmptyTitle>
            <EmptyDescription>
              {binding.rows.length
                ? "Choose All statuses to see every item in this snapshot."
                : "This snapshot does not contain any items."}
            </EmptyDescription>
          </EmptyHeader>
        </Empty>
      )}
    </section>
  );
}

const DataTable = defineComponent({
  name: panelRegistry.DataTable.name,
  description: panelRegistry.DataTable.description,
  props: z.object({ dataRef: z.string() }),
  component: DataTableView,
});

function BarChartView({ props }: { props: { dataRef: string } }) {
  const { panel } = usePanelRuntime();
  const binding = bindingFor(panel, props.dataRef);
  const maximum = Math.max(1, ...binding.counts.map((count) => count.value));
  return (
    <section className="panel-section">
      <h2>{binding.title} counts</h2>
      {binding.counts.length ? (
        <ul className="panel-bars">
          {binding.counts.map((count) => (
            <li key={count.label}>
              <div className="panel-bar-label">
                <span>{count.label}</span>
                <strong>{count.value}</strong>
              </div>
              <progress
                aria-label={`${count.label}: ${count.value}`}
                max={maximum}
                value={count.value}
              />
            </li>
          ))}
        </ul>
      ) : (
        <p className="panel-muted">No snapshot counts are available.</p>
      )}
    </section>
  );
}

const BarChart = defineComponent({
  name: panelRegistry.BarChart.name,
  description: panelRegistry.BarChart.description,
  props: z.object({ dataRef: z.string() }),
  component: BarChartView,
});

function ChecklistView() {
  const reviewed = useStateField<boolean>("$reviewed", false);
  const reviewId = useId();
  return (
    <section className="panel-section">
      <h2>Review</h2>
      <FieldGroup>
        <Field orientation="horizontal">
          <div className="flex w-full min-w-0 items-start gap-3">
            <Checkbox
              id={reviewId}
              checked={reviewed.value ?? false}
              onCheckedChange={(checked) => reviewed.setValue(checked)}
            />
            <FieldContent>
              <FieldLabel htmlFor={reviewId}>
                I reviewed this snapshot
              </FieldLabel>
              <FieldDescription>
                Saved for this panel. Project work stays unchanged.
              </FieldDescription>
            </FieldContent>
          </div>
        </Field>
      </FieldGroup>
    </section>
  );
}

const Checklist = defineComponent({
  name: panelRegistry.Checklist.name,
  description: panelRegistry.Checklist.description,
  props: z.object({}),
  component: ChecklistView,
});

const TaskOverview = defineComponent({
  name: panelRegistry.TaskOverview.name,
  description: panelRegistry.TaskOverview.description,
  props: z.object({ dataRef: z.string() }),
  component: ({ props }) => (
    <>
      <MetricsView props={props} />
      <BarChartView props={props} />
      <DataTableView props={props} />
    </>
  ),
});

const ProjectOverview = defineComponent({
  name: panelRegistry.ProjectOverview.name,
  description: panelRegistry.ProjectOverview.description,
  props: z.object({ dataRef: z.string() }),
  component: ({ props }) => (
    <>
      <MetricsView props={props} />
      <DataTableView props={props} />
    </>
  ),
});

const WorkflowStatus = defineComponent({
  name: panelRegistry.WorkflowStatus.name,
  description: panelRegistry.WorkflowStatus.description,
  props: z.object({ dataRef: z.string() }),
  component: ({ props }) => (
    <>
      <MetricsView props={props} />
      <BarChartView props={props} />
      <DataTableView props={props} />
    </>
  ),
});

const ReviewList = defineComponent({
  name: panelRegistry.ReviewList.name,
  description: panelRegistry.ReviewList.description,
  props: z.object({ dataRef: z.string() }),
  component: ({ props }) => (
    <>
      <DataTableView props={props} />
      <ChecklistView />
    </>
  ),
});

export const library = createLibrary({
  id: "rushdino",
  root: "Panel",
  components: [
    Panel,
    Text,
    Metrics,
    DataTable,
    BarChart,
    Checklist,
    TaskOverview,
    ProjectOverview,
    WorkflowStatus,
    ReviewList,
  ],
  actions: [OpenEntity],
});
