import { Navigate, Route, Routes } from "react-router-dom";
import { WorkspaceLayout } from "./WorkspaceLayout";
import { lazy, Suspense } from "react";
import { Spinner } from "@/components/ui/spinner";

const ChatPage = lazy(() =>
  import("../features/chat/ChatPage").then((module) => ({
    default: module.ChatPage,
  })),
);
const ProjectPage = lazy(() =>
  import("../features/projects/ProjectPage").then((module) => ({
    default: module.ProjectPage,
  })),
);
const TasksPage = lazy(() =>
  import("../features/tasks/TasksPage").then((module) => ({
    default: module.TasksPage,
  })),
);
const AgentInboxPage = lazy(() =>
  import("../features/inbox/AgentInboxPage").then((module) => ({
    default: module.AgentInboxPage,
  })),
);
const TaskDetailPage = lazy(() =>
  import("../features/tasks/TaskDetailPage").then((module) => ({
    default: module.TaskDetailPage,
  })),
);
const ProcessesPage = lazy(() =>
  import("../features/processes/ProcessesPage").then((module) => ({
    default: module.ProcessesPage,
  })),
);
const WorkflowsPage = lazy(() =>
  import("../features/workflows/WorkflowsPage").then((module) => ({
    default: module.WorkflowsPage,
  })),
);
const AgentsPage = lazy(() =>
  import("../features/agents/AgentsPage").then((module) => ({
    default: module.AgentsPage,
  })),
);
const TeamActivityPage = lazy(() =>
  import("../features/team-activity/TeamActivityPage").then((module) => ({
    default: module.TeamActivityPage,
  })),
);
const AgentPage = lazy(() =>
  import("../features/agents/AgentPage").then((module) => ({
    default: module.AgentPage,
  })),
);
const SettingsPage = lazy(() =>
  import("../features/settings/SettingsPage").then((module) => ({
    default: module.SettingsPage,
  })),
);

export function App() {
  return (
    <Suspense
      fallback={
        <div
          className="flex min-h-dvh items-center justify-center gap-2"
          role="status"
        >
          <Spinner />
          Loading workspace…
        </div>
      }
    >
      <Routes>
        <Route element={<WorkspaceLayout />}>
          <Route index element={<Navigate to="/chat" replace />} />
          <Route path="chat" element={<ChatPage />} />
          <Route path="projects/:id" element={<ProjectPage />} />
          <Route path="inbox" element={<AgentInboxPage />} />
          <Route path="tasks" element={<TasksPage />} />
          <Route path="tasks/:id" element={<TaskDetailPage />} />
          <Route path="processes" element={<ProcessesPage />} />
          <Route path="workflows" element={<WorkflowsPage />} />
          <Route
            path="executions"
            element={<Navigate to="/workflows" replace />}
          />
          <Route path="workflows/:id" element={<WorkflowsPage />} />
          <Route path="agents" element={<AgentsPage />} />
          <Route path="team-activity" element={<TeamActivityPage />} />
          <Route path="agents/:id" element={<AgentPage />} />
          <Route path="settings" element={<SettingsPage />} />
          <Route path="*" element={<Navigate to="/chat" replace />} />
        </Route>
      </Routes>
    </Suspense>
  );
}
