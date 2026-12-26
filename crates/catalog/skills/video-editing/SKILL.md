---
name: video-editing
description: Trim, cut, join or retime clips for a montage, retouch footage, render an MP4 and double-check the saved video for incorrect edits, black frames, freezes or silent gaps. Use before delivering a video.
metadata:
  category: media
  tags: video editing, trim, montage, retouch, verify export, quality, render, mp4, speech editing, retakes, nói sai, nói lặp, dựng video, cắt ghép, kiểm tra, đứng hình, mất tiếng
---

# Edit and check a video

Keep a short list of what the operator wants to see and hear, the sources, and the output they requested. For a review alone, leave files untouched and go straight to the checks. Use `video-understanding` for sampling and speech.

## Edit a spoken take

1. Listen through the source once, in order, with `listen_audio`. Overlap pages by a few seconds. Write the preceding page's decisions in `observations` on the next call. Record source ranges, the opening and closing words of each keeper, **every list item, number with units, condition, example and its outcome**, and the complete ending. Mark only uncertain boundaries for a shorter listen. Preserve the original argument unless the operator asked to shorten it.
2. Compare all attempts at a thought, including distant corrections and quick restarts within one breath. Prefer a whole fluent take. A later take can supply missing detail. A word used correctly earlier may also occur in a mistake. Check the words on both sides of **each deletion** for unique material, especially the end of a list, a negation or the second half of a range. Avoid joining two starts of the same phrase.
3. For uncertain boundaries listen to a few seconds of the source on either side. Batch independent short checks. Use `transcribe_words` in the original language for timing and `inspect_audio` for quiet gaps. A long word timestamp or a fluent transcript can hide restarts. Prefer a nearby quiet gap with room for the 0.1 s fade and frame rounding. Keep consonants, the entire final syllable and natural breaths. When uncertain, keep the longer complete thought.

### Before the first MP4

Use `cut` with explicit ends to make an editable draft. **Audition the assembled draft** with `{"action":"listen_audio","path":"Draft.rdvideo","from":0,"to":90}` in output time. Cover the full timeline with short overlaps. Listen inside clips as well as across joins. Compare what you actually hear to the source notes, including the quantities, list endings and outcomes. Record each defect with the output second and the corresponding source interval. A fluent sentence can still omit an important fact.

Correct all findings together in a fresh project, preserving good ranges. Listen to the affected passages again, including adjacent speech, before exporting. Stop replaying unchanged sections once checked. Use the operator's requested name for the finished project. Aim for one MP4 export. If the desktop cannot preview sound, check the planned ranges against the source and disclose the limitation.

## Build an editable cut in My Space

1. For content decisions, inspect the source first. Follow the full argument in a talking-head video. Preserve necessary examples, qualifications and the intended retake. Check both sides of a suspected repeat. For supplied cut points, use the requested times.
2. Give `video` → `cut` a fresh project path and the source intervals to **keep**, in playback order. For example, play two seconds from the demo followed by four seconds at double speed.

```json
{"action":"cut","path":"Review.rdvideo","aspect":"landscape","segments":[{"path":"Demo.mp4","from":1,"to":3},{"path":"Demo.mp4","from":8,"to":12,"speed":2}]}
```

3. The expected length is the sum of each source span divided by speed, rounded down to whole 30 fps frames per clip. Use `look` on the project. Check the order, framing, clip boundaries and source times. For retouch, compare the same moments before and after. Change only requested settings.
4. For an MP4, call `space` → `enqueue_local_render` with the project path and a fresh `operation_id`. Follow `local_job_status` with that ID in the same chat. Use the returned `result` path of the completed render. A pending or failed job is not delivery.

## Check the saved result before reporting success

Use the tools that can reach the saved file. For a chat attachment, inspect `frame_times` with `context_source`. For an export you made in the server workspace, use `view_image` with `frame_times` and, when available, check the streams with `ffprobe` and decode the output with `ffmpeg -v error -xerror -i ./output.mp4 -map 0:V:0 -map '0:a:0?' -f null -`. A My Space path belongs to the linked desktop.

- **Decode** the actual My Space MP4 with `video` → `verify`. Compare duration, dimensions, frame count, frame rate and audio presence with the plan. Continue at `next_from` with a fresh call until the required interval is covered. If `truncated`, split that page into shorter checks. Recheck across page boundaries for gaps and long holds.
- **Review speech** on the saved MP4. For each `review_windows` entry from the final cut, pass its `from`, `to` and `at` to `review_joins` with the MP4 path. Cover all joins in order, up to four calls per batch. Use `listen_audio` for gaps or a single uncut file. Listen for false starts, repeats, clipped syllables or omissions against your source notes. If audio was unavailable, compare a new word transcript of the export and state the listening limitation.
- **Look** at the opening, ending, representative frames and both sides of each changed join in output time. Use pictures from `review_joins` when attached. In the example, check around 2 seconds. Compare to the source. Check for dropped steps, jumps, cropped text, unreadable captions or unintended borders. A successful decode cannot establish any of these.
- **Investigate** black, freeze and silence intervals in context. A fade, static slide or intentional pause may explain them. An audio track may contain only silence. Report any limits on hearing or checking sync.
- **Fix and recheck** within scope. When a speech defect remains, locate it in the original, adjust the source ranges and create a fresh revision. Render and check the revised MP4 again before delivery. Do this without waiting for a follow-up. Preserve the originals. If blocked, identify the unresolved defect and its time. Link the actual deliverable and summarize checks, findings with times, and anything unverified. If only a project was requested, check its preview and identify it as such.
