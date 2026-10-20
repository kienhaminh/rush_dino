import type { ReactNode } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { scenarioSpeeds, type Scenario } from "./useScenario";
import "./ScenarioBar.css";

/**
 * Play, pause and speed for a replay, and a timeline to drag through it.
 * With `marks`, the timeline shows each event, and the step buttons pause on
 * the one before or after.
 */
export function ScenarioBar({
  scenario,
  marks = [],
  children,
}: {
  scenario: Scenario;
  /** Times in ms when something happens, such as a message or a step. */
  marks?: number[];
  children?: ReactNode;
}) {
  const { time, end, playing, speed, setSpeed } = scenario;
  const previous = marks.filter((at) => at < time - 1).at(-1);
  const next = marks.find((at) => at > time + 1);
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
          const item = scenarioSpeeds.find((speed) => speed === value[0]);
          if (item) setSpeed(item);
        }}
      >
        {scenarioSpeeds.map((item) => (
          <ToggleGroupItem key={item} value={item} aria-label={`${item}×`}>
            {item}×
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
      {children}
      <div className="scenario-timeline">
        {marks.length > 0 && (
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label="Previous event"
            disabled={previous == null}
            onClick={() => previous != null && scenario.scrub(previous)}
          >
            <ChevronLeft />
          </Button>
        )}
        <span className="scenario-timeline-track">
          {marks.map((at) => (
            <i
              key={at}
              className={at <= time ? "past" : undefined}
              style={{ left: `${(at / end) * 100}%` }}
              aria-hidden="true"
            />
          ))}
          <input
            type="range"
            aria-label="Scenario time"
            aria-valuetext={`${(time / 1000).toFixed(1)} seconds`}
            min={0}
            max={end}
            step={100}
            value={time}
            style={{ "--progress": `${(time / end) * 100}%` } as object}
            onChange={(event) => scenario.scrub(Number(event.target.value))}
          />
        </span>
        {marks.length > 0 && (
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label="Next event"
            disabled={next == null}
            onClick={() => next != null && scenario.scrub(next)}
          >
            <ChevronRight />
          </Button>
        )}
        <span className="scenario-time">
          {(time / 1000).toFixed(1)} / {(end / 1000).toFixed(1)} s
        </span>
      </div>
    </div>
  );
}
