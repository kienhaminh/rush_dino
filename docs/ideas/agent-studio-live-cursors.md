# Idea: shared agent workspace / studio with live cursors

**Noted:** 2026-11-05 (Asia/Seoul), from Dam  
**Status:** backlog idea only — do not build yet  
**Trigger:** revisit when RushDino gets a shared workspace / studio UI for parallel agents

## Inspiration

X demos Dam shared (visual effect of many agents coordinating):

- https://x.com/iamAdityaAnjana/status/2117971759815344454 — localhost “10 subagents” build; multi-colored cursors + bounding boxes (frontend simulation, Liveblocks/Yjs-like).
- https://x.com/BystAnd3rs/status/2118230474065858703 — openclaudeui.com “38 agents / 360 layers” tour; scripted cursor swarm + dimension boxes.

Likely technique: animated HTML/SVG cursors driven by a script or by real agent events, not OS-level multi-cursor control.

## What to build later

When we ship a shared agent workspace / studio:

1. Each running agent (or subagent) gets a colored cursor + short label on a common canvas.
2. Agents emit events (focus region, editing, waiting, done); the UI moves cursors and draws boxes from those events.
3. Optional replay/tour mode for demos and debugging parallel work.

Keep this out of the recovery / stability track until Dam asks for the studio surface.
