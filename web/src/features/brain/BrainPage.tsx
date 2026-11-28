import { useEffect, useRef, useState } from "react";
import { Navigate, useNavigate, useParams } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import { Brain, Moon, Pin, Search, Zap } from "lucide-react";
import { PageActions } from "@/components/PageActions";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from "@/components/ui/input-group";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useIsMobile } from "@/hooks/use-mobile";
import { brainKeys, dreamsApi, pinnedApi, skillsApi } from "./api";
import { brainTab, recordState, type BrainTab } from "./brain-model";
import { MemoryTab } from "./MemoryTab";
import { PinsTab } from "./PinsTab";
import { DreamsTab } from "./DreamsTab";
import { SkillsTab } from "./SkillsTab";
import "./brain.css";

const views = [
  { value: "memory", label: "Memory", icon: Brain, find: "Search memories" },
  { value: "pins", label: "Rules & Pins", icon: Pin, find: "Search pins" },
  { value: "dreams", label: "Dreams", icon: Moon, find: "Search dreams" },
  { value: "skills", label: "Skills", icon: Zap, find: "Search skills" },
] as const;

/** Whether a key press came from somewhere the user is typing. */
const typing = (target: EventTarget | null) =>
  target instanceof HTMLElement &&
  (target.isContentEditable ||
    ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));

/**
 * What the bots remember and can do, one tab each. Read-only: the bots keep
 * Brain up to date and the operator corrects it by telling Main.
 */
export function BrainPage() {
  const params = useParams();
  const tab = brainTab(params.tab);
  if (!tab) return <Navigate to="/brain/memory" replace />;
  return <BrainScreen key={tab} tab={tab} />;
}

function BrainScreen({ tab }: { tab: BrainTab }) {
  const navigate = useNavigate();
  const [query, setQuery] = useState("");
  const find = useRef<HTMLInputElement>(null);
  const counts = useTabCounts();
  // Below 1024 px the title bar has room for the tabs only: search sits above the page.
  const narrow = useIsMobile(1024);
  const view = views.find((item) => item.value === tab) ?? views[0];

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "/" || event.metaKey || event.ctrlKey) return;
      if (event.defaultPrevented || typing(event.target)) return;
      // An open sheet or menu keeps the keyboard.
      if (document.querySelector("[role=dialog], [role=menu]")) return;
      event.preventDefault();
      find.current?.focus();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const search = (
    <div className={narrow ? "w-full min-w-0" : "w-[248px] min-w-0"}>
      <InputGroup>
        <InputGroupAddon>
          <Search aria-hidden="true" />
        </InputGroupAddon>
        <InputGroupInput
          ref={find}
          type="search"
          aria-label={view.find}
          placeholder={view.find}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              setQuery("");
              event.currentTarget.blur();
            }
          }}
        />
        <InputGroupAddon align="inline-end">
          <kbd
            className="inline-grid h-[18px] min-w-[18px] place-items-center rounded-sm bg-muted font-sans text-xs text-subtle-foreground max-md:sr-only"
            aria-hidden="true"
          >
            /
          </kbd>
        </InputGroupAddon>
      </InputGroup>
    </div>
  );

  return (
    <>
      <PageActions at="leading">
        <Tabs
          value={tab}
          onValueChange={(next) => {
            if (brainTab(String(next))) navigate(`/brain/${next}`);
          }}
        >
          <TabsList aria-label="Brain sections">
            {views.map(({ value, label, icon: Icon }) => (
              <TabsTrigger key={value} value={value}>
                <Icon aria-hidden="true" />
                <span className="max-md:sr-only">{label}</span>
                {counts[value] === undefined ? null : (
                  <span className="text-sm font-normal text-subtle-foreground tabular-nums max-md:sr-only">
                    {counts[value]}
                  </span>
                )}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      </PageActions>
      {narrow ? null : <PageActions>{search}</PageActions>}
      {narrow ? <div className="flex-none px-4 pb-1">{search}</div> : null}
      {tab === "memory" ? (
        <MemoryTab query={query} />
      ) : tab === "pins" ? (
        <PinsTab query={query} />
      ) : tab === "dreams" ? (
        <DreamsTab query={query} />
      ) : (
        <SkillsTab query={query} />
      )}
    </>
  );
}

/** The tab counts, from the same cached queries the tabs read. */
function useTabCounts(): Partial<Record<BrainTab, number>> {
  const records = useQuery({
    queryKey: brainKeys.dreamRecords,
    queryFn: ({ signal }) => dreamsApi.records(signal),
  });
  const pins = useQuery({
    queryKey: brainKeys.pins,
    queryFn: ({ signal }) => pinnedApi.list(signal),
  });
  const skills = useQuery({
    queryKey: brainKeys.skills,
    queryFn: ({ signal }) => skillsApi.list(signal),
  });
  return {
    memory: records.data?.records.filter(
      (record) => recordState(record.status) === "live",
    ).length,
    pins: pins.data?.pins.filter((pin) => !pin.supersededBy).length,
    skills: skills.data?.items.length,
  };
}
