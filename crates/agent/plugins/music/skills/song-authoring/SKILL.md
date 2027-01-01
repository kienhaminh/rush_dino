---
name: song-authoring
description: Compose music or edit a song project with sections, notes, chords and drum patterns.
metadata:
  category: media
---

# Song projects

Start with `music` → `create_file` using kind `song`. Wait for completion.

Read the complete `.song` JSON before editing. Preserve unrelated fields and save against the read revision. On conflict, reread and merge.

Use `format` = `rushdino.song`, `version` = 1, title, language, key, meter, tempo, style and these arrays.

- sections contain name, startBar and bars.
- notes contain bar, beat, pitch, duration and syllable. Bars and beats start at 1. Duration is in beats. Use pitches like C4 or null for rests.
- chords contain bar, beat and symbol.
- tracks contain part, instrument (General MIDI program number), volume, mute and solo. A drum track repeats one bar. Each row in steps (kick, snare and hat) must contain exactly 16 booleans to play.

Check bar and beat ranges, overlapping notes and section boundaries. Read back the project after saving. Distinguish a score check from listening to playback.
