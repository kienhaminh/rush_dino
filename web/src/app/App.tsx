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
const BoardPage = lazy(() =>
  import("../features/board/BoardPage").then((module) => ({
    default: module.BoardPage,
  })),
);
const ChannelsPage = lazy(() =>
  import("../features/channels/ChannelsPage").then((module) => ({
    default: module.ChannelsPage,
  })),
);
const SpacesPage = lazy(() =>
  import("../features/spaces/SpacesPage").then((module) => ({
    default: module.SpacesPage,
  })),
);
const BuildSpacePage = lazy(() =>
  import("../features/build/BuildSpacePage").then((module) => ({
    default: module.BuildSpacePage,
  })),
);
const ResearchSpacePage = lazy(() =>
  import("../features/research/ResearchSpacePage").then((module) => ({
    default: module.ResearchSpacePage,
  })),
);
const OfficeSpacePage = lazy(() =>
  import("../features/office/OfficeSpacePage").then((module) => ({
    default: module.OfficeSpacePage,
  })),
);
const DesignSpacePage = lazy(() =>
  import("../features/design/DesignSpacePage").then((module) => ({
    default: module.DesignSpacePage,
  })),
);
const SettingsPage = lazy(() =>
  import("../features/settings/SettingsPage").then((module) => ({
    default: module.SettingsPage,
  })),
);

function AgentChatRedirect() {
  const { id } = useParams();
  return (
    <Navigate to={id ? `/chat/${encodeURIComponent(id)}` : "/chat"} replace />
  );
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
        <Route path="board" element={<BoardPage />} />
        <Route path="channels" element={<ChannelsPage />} />
        <Route path="spaces" element={<SpacesPage />} />
        <Route path="spaces/build" element={<BuildSpacePage />} />
        <Route path="spaces/build/:sessionId" element={<BuildSpacePage />} />
        <Route path="spaces/research" element={<ResearchSpacePage />} />
        <Route
          path="spaces/research/:experimentId"
          element={<ResearchSpacePage />}
        />
        <Route path="spaces/office" element={<OfficeSpacePage />} />
        <Route path="spaces/office/:pageId" element={<OfficeSpacePage />} />
        <Route path="spaces/design" element={<DesignSpacePage />} />
        <Route path="spaces/design/:fileId" element={<DesignSpacePage />} />
        <Route path="spaces/*" element={<Navigate to="/spaces" replace />} />
        <Route path="settings" element={<SettingsPage />} />
        <Route path="*" element={<Navigate to="/chat" replace />} />
      </Route>
    </Routes>
  );
}
