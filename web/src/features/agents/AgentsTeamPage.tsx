import type { ReactNode } from "react";
import { useSearchParams } from "react-router-dom";
import { PageActions } from "@/components/PageActions";
import { QuietIcon } from "@/components/QuietIcon";
import { HeaderViewSwitch } from "@/app/HeaderViewSwitch";

type View = "agents" | "activity";

const views = [
  { value: "agents", label: "Agents", icon: <QuietIcon name="agents" /> },
  { value: "activity", label: "Activity", icon: <QuietIcon name="trace" /> },
] as const;

/**
 * One page for the agent team: its members, and the messages they send each
 * other. The title bar switches between them; `?view=activity` keeps the
 * choice in the URL.
 */
export function AgentsTeamPage({
  agents,
  activity,
}: {
  agents: ReactNode;
  activity: ReactNode;
}) {
  const [params, setParams] = useSearchParams();
  const view: View = params.get("view") === "activity" ? "activity" : "agents";
  const choose = (next: View) =>
    setParams(
      (current) => {
        const params = new URLSearchParams(current);
        if (next === "activity") params.set("view", next);
        else params.delete("view");
        return params;
      },
      { replace: true },
    );
  return (
    <>
      <PageActions>
        <HeaderViewSwitch
          label="Agent team view"
          value={view}
          options={views}
          onChange={choose}
        />
      </PageActions>
      {view === "activity" ? activity : agents}
    </>
  );
}
