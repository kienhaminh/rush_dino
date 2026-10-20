import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { scenarioSpeeds, type Scenario } from "./useScenario";
import "./ScenarioBar.css";

export function ScenarioBar({
  scenario,
  children,
}: {
  scenario: Scenario;
  children?: ReactNode;
}) {
  const { time, end, playing, speed, setSpeed } = scenario;
  return (
    <div className="scenario-bar">
      <Button variant="outline" size="sm" onClick={scenario.toggle}>
        {playing ? "Pause" : time >= end ? "Play scenario" : "Resume"}
      </Button>
      <Button variant="ghost" size="sm" onClick={scenario.restart}>
        Restart
      </Button>
      <ToggleGroup
        variant="segmented"
        aria-label="Playback speed"
        value={[speed]}
        onValueChange={(value: string[]) => {
          const next = scenarioSpeeds.find((item) => item === value[0]);
          if (next) setSpeed(next);
        }}
      >
        {scenarioSpeeds.map((item) => (
          <ToggleGroupItem key={item} value={item} aria-label={`${item}×`}>
            {item}×
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
      {children}
      <Progress
        aria-label="Scenario progress"
        value={(time / end) * 100}
        className="w-40"
      />
      <span className="scenario-time">{(time / 1000).toFixed(1)} s</span>
    </div>
  );
}
