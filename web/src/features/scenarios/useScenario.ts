import { useEffect, useState } from "react";

export const scenarioSpeeds = ["0.5", "1", "2"] as const;

/** A replay clock: `time` runs from 0 to `end` ms at the chosen speed. */
export function useScenario(end: number) {
  const [time, setTime] = useState(end);
  const [playing, setPlaying] = useState(false);
  const [speed, setSpeed] = useState<(typeof scenarioSpeeds)[number]>("1");
  const [run, setRun] = useState(0);
  useEffect(() => {
    if (!playing) return;
    // Advance once per frame by the time that passed, so the replay keeps
    // an even pace and never steps ahead of what the screen can show.
    let last = performance.now();
    let frame = requestAnimationFrame(function tick(now) {
      const step = (now - last) * Number(speed);
      last = now;
      setTime((current) => {
        const next = Math.min(end, current + step);
        if (next >= end) setPlaying(false);
        return next;
      });
      frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
  }, [playing, speed, end]);
  const restart = () => {
    setTime(0);
    setRun((value) => value + 1);
    setPlaying(true);
  };
  return {
    time,
    end,
    playing,
    speed,
    setSpeed,
    run,
    restart,
    pause: () => setPlaying(false),
    /** Jumps to `at` ms and keeps playing from there. */
    seek: (at: number) => {
      setTime(Math.min(end, Math.max(0, at)));
      setRun((value) => value + 1);
      setPlaying(true);
    },
    /** Pauses on `at` ms, to look at one moment. */
    scrub: (at: number) => {
      setPlaying(false);
      setTime(Math.min(end, Math.max(0, at)));
    },
    toggle: () => (time >= end ? restart() : setPlaying(!playing)),
  };
}

export type Scenario = ReturnType<typeof useScenario>;
