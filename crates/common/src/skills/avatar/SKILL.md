---
name: avatar
description: Design a dinosaur teammate's avatar from its personality, with a one-of-a-kind body, a still SVG and a seamless 5-second Lottie whose rest face, idle, gaze, blinks and beats all show the same temperament. Use when the user or agent-generator wants an avatar, mascot or profile animation for a dinosaur, or asks to redo or fix one.
metadata:
  author: RushDino
  version: "2"
  category: creative
  tags: avatar, lottie, svg, dinosaur, animation, personality
allowed-tools: read write edit glob bash
---

# Dinosaur avatar

**Personality first. One trait, every layer. Composed, never copied.**

Deliver three files in the working folder, using the workspace-relative `avatars/` convention: `avatars/<name>.svg` (rest pose), `avatars/<name>.lottie.json` (5 s loop) and `avatars/<name>.character.json`. The character file is the durable record: a later run reads it and keeps the same body and temperament.

Read on demand: `references/temperament.md` (traits and their motion), `references/body-kit.md` (building a body, the character file), `references/motion.md` (Lottie rules, beats, code). They sit beside this file in the RushDino home under `skills/avatar/`.

## Steps

1. **Read the agent.** The personality belongs to the agent, so start there: run `rushdino agent get <name> --json` in `bash`, and take its `temperament` (a primary trait, optionally a secondary after a comma), description and system prompt. Never invent a different one. If the member has no temperament (it predates temperaments), choose one from its description and role by the rules in `references/temperament.md`, save it once with `rushdino agent create --name <name> --temperament <trait>` (passing the fields it already has), and tell the user; from then on it is fixed. If `avatars/<name>.character.json` exists, load it and keep its body unless the user asks for a change; a new hat is not a new personality. A personality never changes on an existing agent: if the user wants a different one, say so and offer to replace the agent (`rushdino agent delete <name>` removes its workspace, then `rushdino agent create --new` creates a new one with the new temperament), then draw the new agent's avatar. The old avatar files stay in `avatars/` until the user removes them.
2. **Write the personality sheet** for the agent's trait. One line each for `rest`, `idle`, `gaze`, `blink`, `beat`, `emote` and `followThrough`, every line saying how the same trait shows in that layer. Choose one signature beat, and read the other `avatars/*.character.json` so it is not one a teammate already uses.
3. **Compose the body** from the kit in `references/body-kit.md`: head shape, accessory family, marks, eyes, palette. For every accessory decide what it is made of (`rigid` or `soft`) and what it is attached to (the head, or the face), and write both in the character file. The six reference designs are examples, not a menu. The body must be at least 30 degrees of hue from every teammate and differ from each in head shape or accessories.
4. **Write the character file**, then draw the rest pose as SVG. It must read as a dinosaur at 44 px, and the rest face must already show the trait: a grumpy character is grumpy at frame 0.
5. **Generate the Lottie from the same parts.** If `node` or `python3` exists (check with `bash`), write a generator that emits both files from one parts list; otherwise write the JSON by hand. Build the idle layer first, then two to four beats chosen and timed by the trait (`references/motion.md`).
6. **Check.** Run the anatomy check, answer the visual rubric, go through the checklist. Fix the drawing or the motion until every line passes. Change the character file only when the design itself changed, and say so.
7. **Report** the three paths, the trait and signature beat, what was rendered versus only checked structurally, and every warning. Never claim playback you did not see. The SVG is the still for places that cannot play Lottie.

## Physical logic

A drawing can pass every number and still be wrong in the way a real animal could not be. Before you draw or animate a part, answer four questions about it, and write the answers down in the character file:

1. **What is it made of?** Bone, horn, plate, spike, hood crest, dome and beak are `rigid`: they have no motion of their own and go wherever the head goes. Ear, tuft, ruff and fleshy lobe are `soft`: they may lag and swing, up to 16 degrees. A bony part that wags or ripples looks like a toy on a spring.
2. **What is it attached to?** A part on the face (a nose horn, brow horns, the eyes, brows, nostrils, mouth, cheeks, lids) lives inside the `face` group and slides with it. A part that grows from the skull rides the head. A nose horn that stays still while the nostrils slide shows a gap.
3. **Does it come in a pair?** Eyes, brows, nostrils, plates, spikes, lids and cheeks have a left and a right. One may do something the other does not (a raised brow, a wink), but both exist at rest.
4. **Does it grow from the head or sit on it?** Draw it behind the head with its base buried inside, so the outline stays clean. The face is one centre line: nostrils between the eyes, the mouth under the nostrils, the eyes above both.

The check enforces what it can see (`S6`, `S8` to `S11`, `D10` to `D12`). It cannot tell whether a motion is sensible, so ask the same four questions of every moving part in the rubric below, and name the part when you say it passes.

## One trait, every layer

The personality sheet is the spine. Each layer must show the same trait, in the same words:

| Layer | Where the trait shows |
|---|---|
| rest | brow slope, mouth curve, lid height, head tilt at frame 0 |
| idle | breath rate and depth, sway, small tics between beats |
| gaze | steady, scanning, darting or averted |
| blink | how often, how fast, single or double |
| beat | which moves, how many, their tempo, amplitude and spring |
| emote | which symbols, and when |
| followThrough | how loosely accessories and the face lag the head |

Two teammates with the same trait still differ: their signature beats, beat timings, hue and bodies do. A sheet line that could belong to any other trait is wrong.

## Anatomy and temperament check

Run it after every change and before you report. It needs `node`. The `bash` tool starts in the server's folder, not in your working folder and not in the RushDino home, so set `cwd` to your working directory (the folder that holds `avatars/`) and call the script by its absolute path, in the RushDino home (`~/.rushdino`, or `$RUSHDINO_HOME` when set):

```sh
node "${RUSHDINO_HOME:-$HOME/.rushdino}/skills/avatar/scripts/anatomy_check.mjs" avatars/<name>.lottie.json --spec avatars/<name>.character.json --assigned "<the agent's temperament>" --team avatars --svg avatars/<name>.svg
```

If `node` reports that it cannot find the script, use the folder you read this SKILL.md from instead. A `FAIL` line is a drawing fault; an `X0` line means the check itself stopped early, so fix the errors above it and run it again.

It evaluates every frame itself, so no renderer is needed, and exits 1 on any `FAIL`; each line names the check, the part, the frames and a fix.

- **F** file rules: header, allowed items, static colours, keyframes that start at 0, end at 120 and close.
- **S** body: colour for the declared hue, declared accessories present, placed on the right part of the head and in the right layer, mirrored pairs, any left or right part having its partner (a lone brow looks missing), eye level, spacing, size and row, hue and silhouette against teammates. `S9` is the material of each accessory, `S10` keeps face parts inside the face group, `S11` keeps the nostrils and mouth on one centre line under the eyes, and `S8` is the attachment look: a big accessory (15% of the head's area or more) with under a quarter of it inside the head rests on the head instead of growing from it (error), one drawn over the head reads as a hat (warning), and a hairline channel of background between the accessory and the head, which the floating and separation checks allow up to 2 px, is an error.
- **D** motion: every accessory stays attached, face parts stay in the head, pupils in the eyes, the head keeps its volume, eyes are covered by lids and never squashed, emotes stay off the eyes and inside the canvas, the loop closes, frame 0 matches the SVG, a `rigid` accessory never swings, slides or pulses against the head, or against the face when it sits on the face (`D10`), a `soft` one stays within 16 degrees and about 15% squash (`D11`), and a front accessory never covers an eye, the mouth or the nostrils (`D12`).
- **L** face layout, at every half frame: a brow clear of both eyes (`L1`) and over its own eye (`L2`), a lid that is a cap swept from the top of the eye, never a blob or lens mid-blink (`L3`), a lid that never covers a brow or mark (`L4`), the closed-eye line only on a closed eye (`L5`) and always on one (`L6`), pupils looking the same way and staying inside their eye whites, glints inside their pupils (`L7`), nostrils, mouth and cheeks clear of the eyes and of each other (`L8`), and the face centred with room around and between the eyes (`L9`). The numbers are in `references/body-kit.md` under Face layout.
- **P** personality: the character file carries the trait the agent was assigned and a complete sheet; measured speed, travel, tilt, beat count and rhythm, glances, blinks, rest brows and mouth stay inside the trait's bands. These are warnings you must fix or explain.

For a reference design pass `--species NAME --trait NAME` instead of `--spec`. Use `--metrics` to print the measured dials. To fix a `FAIL`, change the drawing; a wrong body, wrong hue or wrong species is fixed in the artwork.

The script cannot see. When a renderer is available, render a contact sheet of every frame (0-119) and look at it, then answer the rubric in two passes, naming the frames you looked at. With no renderer, say the rubric was skipped.

**Overall**, from frame 0 and each beat's peak, at full size and at 44 px:

1. Would a stranger name the animal as a dinosaur, and the character as its declared trait, from frame 0 alone?
2. Is the face one block on one centre line, with room around it: eyes level and apart, nostrils between them, the mouth under the nostrils, the brows reading as belonging to the eyes?
3. Does every accessory grow out of the head, with its base hidden behind the head outline, and none cover the face? A crest that looks like a hat or a separate piece fails this even when the check passes.
4. At each beat's peak does the head keep its shape with the face still on it?
5. Do the first and last frames look identical, and does every layer of the sheet show the same trait?
6. For every part that moves, can you say what it is made of, what it is attached to, and what would move it? A bony part that moves by itself, or a face part that moves without the face, fails.

**Detail**, part by part, at full size, through the frames where that part moves:

1. Brows: is there head between each brow and its eye at every frame, also when the brows lower or the eyes widen?
2. Lids, frame by frame through every blink and half-lid: does the lid sweep down from the top of the eye as a cap with a straight or tilted edge, never a blob, a lens or a white crescent above it? Is the eye white fully covered while the closed-eye line shows, and does the line vanish the frame the lid starts to open?
3. Pupils and glints: do both pupils look the same way, stay inside their eye whites, and keep their glints inside on the same side?
4. Nostrils, mouth and cheeks: at their biggest frame (a widened eye, an open mouth, a cheek that appears), is there head between each of them and the eyes and each other?
5. Pairs: does everything that comes in a pair have both sides, and is anything that exists on one side only there for a reason?

## Checklist

Each line must pass; report any you could not run.

- The anatomy check exits 0 and you listed its warnings.
- The visual rubric is answered, or you said it was skipped.
- Margin budget: 16 px minus (vertical travel + width x horizontal scale growth / 2 + part radius x sin(rotation)) is still at least 0 for the widest and tallest part. Wide bodies get about 2% squash and at most 4 degrees of tilt.
- The face layout passes overall and in detail: no `L` error, every `L` warning fixed or explained, and both rubric passes answered.
- At the blink frame the eye white is fully covered and the closed-eye line shows.
- The file is under 120 KB, and keyframes exist only where the property moves.
- If a renderer is available (a browser with lottie-web, or an SVG rasteriser for the still), compare frame 0 with the SVG. If none is, say that motion was checked structurally only.
