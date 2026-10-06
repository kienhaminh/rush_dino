import { Navigate, Route, Routes } from "react-router-dom";
import { WorkspaceLayout } from "./WorkspaceLayout";
import { ChatPage } from "../features/chat/ChatPage";
import { ProjectsPage } from "../features/projects/ProjectsPage";
import { ProjectPage } from "../features/projects/ProjectPage";
import { AgentsPage } from "../features/agents/AgentsPage";
import { AgentPage } from "../features/agents/AgentPage";
import { SettingsPage } from "../features/settings/SettingsPage";

export function App() {
  return (
    <Routes>
      <Route element={<WorkspaceLayout />}>
        <Route index element={<Navigate to="/chat" replace />} />
        <Route path="chat" element={<ChatPage />} />
        <Route path="projects" element={<ProjectsPage />} />
        <Route path="projects/:id" element={<ProjectPage />} />
        <Route path="agents" element={<AgentsPage />} />
        <Route path="agents/:id" element={<AgentPage />} />
        <Route path="settings" element={<SettingsPage />} />
        <Route path="*" element={<Navigate to="/chat" replace />} />
      </Route>
    </Routes>
  );
}
