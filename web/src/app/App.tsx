import { Navigate, Route, Routes, useParams } from "react-router-dom";
import { WorkspaceLayout } from "./WorkspaceLayout";
import { lazy } from "react";

const ChatPage = lazy(() =>
  import("../features/chat/ChatPage").then((module) => ({
    default: module.ChatPage,
  })),
);
const TeamActivityPage = lazy(() =>
  import("../features/team-activity/TeamActivityPage").then((module) => ({
    default: module.TeamActivityPage,
  })),
);
const BrainPage = lazy(() =>
  import("../features/brain/BrainPage").then((module) => ({
    default: module.BrainPage,
  })),
);
const SpacesPage = lazy(() =>
  import("../features/spaces/SpacesPage").then((module) => ({
    default: module.SpacesPage,
  })),
);
const CodingSpacePage = lazy(() =>
  import("../features/spaces/CodingSpacePage").then((module) => ({
    default: module.CodingSpacePage,
  })),
);
const SettingsPage = lazy(() =>
  import("../features/settings/SettingsPage").then((module) => ({
    default: module.SettingsPage,
  })),
);

function AgentChatRedirect() {
  const { id } = useParams();
  return <Navigate to={id ? `/chat/${encodeURIComponent(id)}` : "/chat"} replace />;
}

export function App() {
  return (
    <Routes>
      <Route element={<WorkspaceLayout />}>
        <Route index element={<Navigate to="/chat" replace />} />
        <Route path="chat" element={<ChatPage />} />
        <Route path="chat/:agentId" element={<ChatPage />} />
        <Route path="agents" element={<Navigate to="/chat" replace />} />
        <Route path="agents/:id" element={<AgentChatRedirect />} />
        <Route path="team-activity" element={<TeamActivityPage />} />
        <Route path="brain" element={<Navigate to="/brain/memory" replace />} />
        <Route path="brain/:tab" element={<BrainPage />} />
        <Route path="spaces" element={<SpacesPage />} />
        <Route path="spaces/coding" element={<CodingSpacePage />} />
        <Route path="settings" element={<SettingsPage />} />
        <Route path="*" element={<Navigate to="/chat" replace />} />
      </Route>
    </Routes>
  );
}
