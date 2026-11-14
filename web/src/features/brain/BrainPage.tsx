import { Navigate, useNavigate, useParams } from "react-router-dom";
import { FileText, Sparkles } from "lucide-react";
import { HeaderViewSwitch } from "@/app/HeaderViewSwitch";
import { PageActions } from "@/components/PageActions";
import { brainTab, type BrainTab } from "./brain-model";
import { MemoryTab } from "./MemoryTab";
import { SkillsTab } from "./SkillsTab";
import "./brain.css";

const views = [
  { value: "memory", label: "Memory", icon: <FileText /> },
  { value: "skills", label: "Skills", icon: <Sparkles /> },
] as const;

/** What the agent remembers and can do, one tab each. */
export function BrainPage() {
  const params = useParams();
  const navigate = useNavigate();
  const tab = brainTab(params.tab);
  if (!tab) return <Navigate to="/brain/memory" replace />;
  return (
    <>
      <PageActions>
        <HeaderViewSwitch<BrainTab>
          label="Brain view"
          value={tab}
          options={views}
          onChange={(next) => navigate(`/brain/${next}`)}
        />
      </PageActions>
      {tab === "memory" ? <MemoryTab /> : <SkillsTab />}
    </>
  );
}
