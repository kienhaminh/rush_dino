# Editing and verifying video in My Space

Keep a short note of the requested outcome, source files, and target filename. Leave files untouched for review-only requests.

## Choose the editorial angle

For a creative brief, sample the picture and listen to the strongest takes before proposing a direction. If the angle is open, pitch a specific opening and payoff grounded in the recording. Explain what you would cut and why. Confirm this choice before building. If the brief is settled or the operator delegated the choice, proceed. A trim or format request needs no creative pitch.

For TikTok, Reels and Shorts, start on a concrete tension or surprising result the clip can deliver. Make the first two seconds legible on mute. Cut greetings, dead starts and repeated setup. Keep one coherent idea with evidence and a clean ending. If the source cannot support the promise, narrow the hook or recommend a pickup line. Never turn an uncertain name, number or prediction into a factual headline.

### When a draft misses the brief

In the operator chat, inspect the saved cut. If the reason is unclear, seek an independent specialist critique of the weakest choice before committing to another version. When available, assign the verified MP4 via `tasks.files` and ask for a timestamp, viewer impact and one specific remedy. Keep the brief neutral. Respect solo requests. Reviewers work directly from the assigned file and never delegate the same review again.

Take a position. Recommend what to keep and what to remove. If a meaningful change needs a new angle or material, ask for that decision. If the source lacks a payoff, say what is missing rather than inventing it.

## 1. Edit a spoken take

1. **Listen in order:** cover the source with overlapping `listen_audio` windows. Record the previous window's findings in `observations` on the next call: absolute source ranges, opening/closing words of each keeper, every list item, number with units, condition, example and outcome, and the complete ending.
2. **Compare attempts:** prefer one whole fluent take over stitched fragments. Check both sides of every deletion for unique details (list endings, negations, ranges). Listen to the proposed sequence without picture. Reject a second introduction, a pronoun before its subject or a return to setup after the answer. Prefer a shorter complete thought over a second opening.
3. **Anchor uncertain cuts:** use short `listen_audio` checks, `transcribe_words` in the spoken language, and `inspect_audio` to find quiet gaps with room for the 0.1 s fade and frame rounding. Keep full final syllables and natural breaths.

## 2. Build and audition the `.rdvideo` draft

1. Call `video` → `cut` with a **new** project path and the source intervals to **keep** in playback order:
   ```json
   {"action":"cut","path":"Review.rdvideo","aspect":"landscape","segments":[{"path":"Demo.mp4","from":1,"to":3},{"path":"Demo.mp4","from":8,"to":12,"speed":2}]}
   ```
   Expected length is the sum of each span divided by speed, rounded down to whole 30 fps frames per clip.
   For a vertical short, use portrait when framing allows. Add a brief original hook in `titles` and readable spoken phrases in `captions` unless the source already has them or the brief excludes them. Both arrays take `{"from":0,"to":1.5,"text":"…"}` in **output seconds**. Start each phrase at its spoken beat, adding prior clip lengths and dividing source offsets by speed. Verify names against the audio. Keep each cue short enough for one or two lines on a phone. Avoid a title that just duplicates the caption.

   Use measured changes of scale at a turn in the story, e.g. `"zoom":1.10` on one segment if the face stays clear. Keep a natural speaking rhythm. Listen before increasing speed. Avoid arbitrary cuts and constant zooms.
2. Call `look` on the project to check framing, order, and clip boundaries. For `retouch`, compare the same moments before and after and change only requested settings.
3. **Audition before exporting:** play back the full `.rdvideo` draft in output time with `listen_audio` (short overlaps, covering joins and clip interiors). Compare against your source notes, fix all defects together in a fresh project, and re-listen to changed passages. Aim for one MP4 export.
4. Render via `space` → `enqueue_local_render` with a fresh `operation_id`, and poll `local_job_status` in the same chat until it returns the completed `result` path.

## 3. Verify the saved MP4

- **Decode & specs:** run `video` → `verify` across the full duration (follow `next_from`; split if `truncated`). For server-workspace files, use `ffprobe` and `ffmpeg -v error -xerror -i ./output.mp4 -map 0:V:0 -map '0:a:0?' -f null -`. Confirm duration, dimensions, frame rate, and audio track.
- **Review joins & speech:** pass each `review_windows` entry from the final cut (`from`, `to`, `at`) to `review_joins` on the saved MP4 (up to 4 calls per batch). Check for false starts, repeats, clipped syllables, jumps, cropped text, or unintended borders.
- **Watch as a viewer.** Inspect opening, changes of scale, text changes and ending on the actual MP4. Read the hook muted, then listen for alignment, natural pace and payoff. Check for text over a face or phone controls. Compare against the original complaint before recommending delivery. Keep corrections with the editor who has write access.
- **Investigate anomalies:** inspect black, freeze, and silence intervals in context. Note any listening or sync limitations.
- **Fix and recheck:** if defects remain within scope, adjust source ranges into a fresh revision, re-render, and re-verify before delivery. Preserve originals and link the actual deliverable.
