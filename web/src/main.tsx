import { TooltipProvider } from "@/components/ui/tooltip";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { App } from "./app/App";
import { ReloadOnRebuild } from "./app/ReloadOnRebuild";
import "@fontsource/be-vietnam-pro/400.css";
import "@fontsource/be-vietnam-pro/500.css";
import "@fontsource/be-vietnam-pro/600.css";
import "@fontsource/be-vietnam-pro/700.css";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/500.css";
import "./styles.css";
import { initializeAppearance } from "./features/settings/general/appearance";
import { workspaceUrl } from "@/lib/workspaceUrl";
import { captureBrowserSession } from "@/lib/browserSession";

captureBrowserSession();
const canonicalUrl = workspaceUrl(new URL(window.location.href));
if (canonicalUrl !== `${location.pathname}${location.search}${location.hash}`) {
  window.history.replaceState(window.history.state, "", canonicalUrl);
}
initializeAppearance();

const queryClient = new QueryClient({
  defaultOptions: {
    queries: { staleTime: 5000, retry: 2, refetchOnWindowFocus: false },
    mutations: { retry: false },
  },
});
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <ReloadOnRebuild />
        <TooltipProvider>
          <App />
        </TooltipProvider>
      </BrowserRouter>
    </QueryClientProvider>
  </StrictMode>,
);
