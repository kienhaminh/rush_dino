import {
  createLibrary,
  defineComponent,
  useStateField,
  useTriggerAction,
} from "@openuidev/react-lang";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../../components/ui/select";
import { z } from "zod/v4";

const taskFilterOptions = [
  { label: "All", value: "All" },
  { label: "Pending", value: "Pending" },
  { label: "Complete", value: "Complete" },
];

const Summary = defineComponent({
  name: "Summary",
  description: "Read-only snapshot",
  props: z.object({ title: z.string(), detail: z.string() }),
  component: ({ props }) => (
    <header>
      <span className="eyebrow">RUSHDINO · SAMPLE DATA</span>
      <h1>{props.title}</h1>
      <p>{props.detail}</p>
    </header>
  ),
});
const TaskTable = defineComponent({
  name: "TaskTable",
  description: "Filter the trusted task snapshot locally",
  props: z.object({ count: z.number().int().min(1).max(200).optional() }),
  component: function TaskTableView({ props }) {
    const filter = useStateField<string>("$filter", "All");
    const rows = Array.from({ length: props.count ?? 6 }, (_, i) => ({
      name: `Task ${i + 1}`,
      status: i % 3 ? "Complete" : "Pending",
    }));
    return (
      <section>
        <label>
          Task filter
          <Select
            items={taskFilterOptions}
            value={filter.value}
            onValueChange={(value) => {
              if (typeof value === "string") filter.setValue(value);
            }}
          >
            <SelectTrigger aria-label="Task filter" className="w-32">
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="start" alignItemWithTrigger={false}>
              <SelectGroup>
                {taskFilterOptions.map((option) => (
                  <SelectItem key={option.value} value={option.value}>
                    {option.label}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
        </label>
        <table>
          <caption>Project tasks</caption>
          <thead>
            <tr>
              <th>Task</th>
              <th>Status</th>
            </tr>
          </thead>
          <tbody>
            {rows
              .filter(
                (r) => filter.value === "All" || r.status === filter.value,
              )
              .map((r) => (
                <tr key={r.name}>
                  <td>{r.name}</td>
                  <td>{r.status}</td>
                </tr>
              ))}
          </tbody>
        </table>
      </section>
    );
  },
});
const ProgressChart = defineComponent({
  name: "ProgressChart",
  description: "Accessible snapshot chart",
  props: z.object({}),
  component: () => (
    <section>
      <h2>Weekly completions</h2>
      <div
        className="chart"
        role="img"
        aria-label="Week 1: 2; Week 2: 4; Week 3: 8 tasks complete"
      >
        {[2, 4, 8].map((v, i) => (
          <div key={i}>
            <span>{v}</span>
            <div className="bar" style={{ height: v * 10 }} />
            <small>Week {i + 1}</small>
          </div>
        ))}
      </div>
    </section>
  ),
});
const Checklist = defineComponent({
  name: "Checklist",
  description: "Local exploration state, not task completion",
  props: z.object({}),
  component: function ChecklistView() {
    const checked = useStateField<boolean>("$reviewed", false);
    return (
      <section>
        <h2>Release checklist</h2>
        <label>
          <input
            type="checkbox"
            checked={checked.value}
            onChange={(e) => checked.setValue(e.target.checked)}
          />{" "}
          Review release notes
        </label>
        <p className="muted">
          Selection stays in this client. It does not complete a task.
        </p>
      </section>
    );
  },
});
const OpenProject = defineComponent({
  name: "OpenProject",
  description: "Request an allowlisted host action",
  props: z.object({}),
  component: function OpenProjectView() {
    const trigger = useTriggerAction();
    return (
      <button
        onClick={() =>
          void trigger("Open sample project", undefined, {
            type: "openEntity",
            params: { entityId: "sample-project" },
          })
        }
      >
        Open sample project
      </button>
    );
  },
});
const Panel = defineComponent({
  name: "Panel",
  description: "Bounded panel",
  props: z.object({
    children: z.array(
      z.union([
        Summary.ref,
        TaskTable.ref,
        ProgressChart.ref,
        Checklist.ref,
        OpenProject.ref,
      ]),
    ),
  }),
  component: ({ props, renderNode }) => (
    <article>{renderNode(props.children)}</article>
  ),
});
export const library = createLibrary({
  components: [
    Panel,
    Summary,
    TaskTable,
    ProgressChart,
    Checklist,
    OpenProject,
  ],
  root: "Panel",
});
