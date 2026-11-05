import { Navigate, Route, Routes } from "react-router-dom";
import { WorkspaceLayout } from "./WorkspaceLayout";
import { AgentsTeamPage } from "../features/agents/AgentsTeamPage";
import { lazy } from "react";

const TelegramPage = lazy(() =>
  import("../features/channels/TelegramPage").then((module) => ({
    default: module.TelegramPage,
  })),
);
const ChatPage = lazy(() =>
  import("../features/chat/ChatPage").then((module) => ({
    default: module.ChatPage,
  })),
);
const ProjectsIndex = lazy(() =>
  import("../features/projects/ProjectsIndex").then((module) => ({
    default: module.ProjectsIndex,
  })),
);
const ProjectPage = lazy(() =>
  import("../features/projects/ProjectPage").then((module) => ({
    default: module.ProjectPage,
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
const WorkflowDefinitionPage = lazy(() =>
  import("../features/processes/WorkflowDefinitionPage").then((module) => ({
    default: module.WorkflowDefinitionPage,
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
const StudiosPage = lazy(() =>
  import("../features/studios/StudiosPage").then((module) => ({
    default: module.StudiosPage,
  })),
);
const StudioPage = lazy(() =>
  import("../features/studios/StudioPage").then((module) => ({
    default: module.StudioPage,
  })),
);
const ExperimentsPage = lazy(() =>
  import("../features/experiments/ExperimentsPage").then((module) => ({
    default: module.ExperimentsPage,
  })),
);
const LearningPage = lazy(() =>
  import("../features/learning/LearningPage").then((module) => ({
    default: module.LearningPage,
  })),
);
const AutomationsPage = lazy(() =>
  import("../features/automations/AutomationsPage").then((module) => ({
    default: module.AutomationsPage,
  })),
);
const BrainPage = lazy(() =>
  import("../features/brain/BrainPage").then((module) => ({
    default: module.BrainPage,
  })),
);
const SettingsPage = lazy(() =>
  import("../features/settings/SettingsPage").then((module) => ({
    default: module.SettingsPage,
  })),
);

export function App() {
  return (
    <Routes>
      <Route element={<WorkspaceLayout />}>
        <Route index element={<Navigate to="/chat" replace />} />
        <Route path="chat" element={<ChatPage />} />
        <Route path="chat/telegram" element={<TelegramPage />} />
        <Route path="chat/telegram/:id" element={<TelegramPage />} />
        <Route path="projects" element={<ProjectsIndex />} />
        <Route path="projects/:id" element={<ProjectPage />} />
        <Route path="inbox" element={<AgentInboxPage />} />
        <Route path="tasks" element={<Navigate to="/inbox" replace />} />
        <Route path="tasks/:id" element={<TaskDetailPage />} />
        <Route
          path="processes"
          element={<Navigate to="/workflows" replace />}
        />
        <Route path="workflows" element={<ProcessesPage />} />
        <Route
          path="executions"
          element={<Navigate to="/workflows" replace />}
        />
        <Route
          path="workflows/library/:id"
          element={<WorkflowDefinitionPage />}
        />
        <Route path="workflows/:id" element={<WorkflowsPage />} />
        <Route
          path="agents"
          element={
            <AgentsTeamPage
              agents={<AgentsPage />}
              activity={<TeamActivityPage />}
            />
          }
        />
        <Route
          path="team-activity"
          element={<Navigate to="/agents?view=activity" replace />}
        />
        <Route path="agents/:id" element={<AgentPage />} />
        <Route path="studios" element={<StudiosPage />} />
        <Route path="studios/:id" element={<StudioPage />} />
        <Route path="experiments" element={<ExperimentsPage />} />
        <Route path="experiments/:id" element={<ExperimentsPage />} />
        <Route path="learning" element={<LearningPage />} />
        <Route path="automations" element={<AutomationsPage />} />
        <Route path="brain" element={<Navigate to="/brain/memory" replace />} />
        <Route path="brain/:tab" element={<BrainPage />} />
        <Route path="settings" element={<SettingsPage />} />
        <Route path="*" element={<Navigate to="/chat" replace />} />
      </Route>
    </Routes>
  );
}
