---
title: "Music"
description: "Planned: songs as a file kind in Spaces, written by a songwriting teammate whose melody, lyrics and simple arrangement are checked by code."
---

A song is a `*.song` file in a [Space](spaces.md). The operator opens it in its own window, with its own team chat, and asks Main for a song or a change; Main delegates to a songwriting teammate, which composes a melody and its lyrics in Vietnamese or English, arranges it simply with chords, a style, bass and drums, and checks it before it answers. The operator can also change the arrangement in the song's window.

<Info>**Status:** Partly built. Built: the `song` file kind, RushDino's `.song` format version 1 (chosen over MIDI), the empty-song template from the New menu and the `space` tool, and reading and writing songs through the Space file routes and the `space` tool. Not built: the songwriting teammate and skill, the checker, the arrangement rules, the song window's staff, tracks, playback and downloads. Open questions are listed under the rules below.</Info>

## How a song is written

```mermaid
flowchart LR
    O[Operator in the song's window] -->|asks in the file's chat| M[Main]
    M -->|delegates| S[Songwriter]
    S -->|notes, syllables, chords, style| C[Checker]
    E[Operator in the song's window] -->|chords, style, mix| C
    C -->|refusal or flags| S
    C -->|valid draft| G[Part generator]
    G --> F[(The .song file in the Space)]
    S -->|song and remaining flags| M
    M -->|one answer| O
    F --> W[Song window: staff, tracks, mix, playback]
```

## Rules

### Songs and checks

Decided, not built, except the `.song` format and file kind. A song is a file of a Space and its chat is the file's team chat ([Spaces](spaces.md#one-team-chat-per-file)).

- **What it does.** A songwriting teammate composes a melody and its lyrics, in Vietnamese or English. The operator asks Main; Main delegates to the teammate.
- **A song is one sung voice and an optional arrangement.** The voice has a key, a meter, a tempo, one line of notes, lyrics attached note by note, and named sections such as verse and chorus. The [arrangement](#arrangement) adds chords, a style, generated parts and a mix; the voice stays the only sung part.
- **A song is stored as `.song` JSON, RushDino's own format** (`"format": "rushdino.song"`, `"version": 1`): title, language, key, meter, tempo, sections, notes (bar, beat, pitch, duration, syllable), chords (bar, beat, symbol), style, and tracks (part, instrument, volume, mute, solo). The operator chose it over MIDI. A writer keeps the keys it does not change.
- **The teammate writes a compact list of notes, never notation text.** Each note has a pitch, a duration and its syllable. Once the checker exists, code checks the list before the `.song` file is written, so a malformed song is never stored.
- **Validity blocks a save.** Every bar holds exactly its meter, every pitch belongs to the declared key, the line stays inside the song's vocal range, and every sung note carries a syllable. A draft that breaks one of these is refused with the bar and note that broke it.
- **Fit is flagged, not blocked.** A syllable whose tone or stress fights its note is saved with a flag. The teammate must name the remaining flags in its answer, and the operator decides whether to keep or change them.
- **Vietnamese fit reads the tone from the written syllable.** Tones have a height: sắc and ngã are high, ngang is mid, hỏi is low-mid, huyền and nặng are low. Between two neighbouring syllables of one phrase, the melody must not move against the tones: a higher tone on a lower note, or a lower tone on a higher note, is a clash. Two different heights on the same pitch is a weak fit. When one syllable is sung over several notes, a rising tone (sắc, ngã, hỏi) must not fall and a falling tone (huyền, nặng) must not rise.
- **English fit reads stress from a pronunciation dictionary.** In a word of several syllables, the stressed syllable must not sit on a weaker beat than an unstressed syllable of the same word. One-syllable words are free. A word the dictionary does not hold is reported as unchecked, never guessed.
- **The dictionary is data shipped with the binary:** the CMU Pronouncing Dictionary. It is the one thing songwriting takes from outside; RushDino cannot author it.
- **Two paths, one checker.** The melody and lyrics change only through the song's chat. The arrangement also changes in the song's window. Both paths save through the same checker, so nothing reaches the file unchecked.
- **Songs are found like any file.** A song is an entry of its Space's tree and, when a bot made it, of the Space's Results; New song in the Space's New menu makes an empty `.song`.
- **The song window shows one song.** It draws the staff with lyrics under the notes, the chord symbols above it and the flagged syllables and notes marked, lists the checks the newest save passed and the remaining fit flags, and shows the selected note's pitch, position, syllable and tone or stress, or the selected chord. A timeline under it shows sections and one track per part (melody, chords, accompaniment, bass, drums), each with its instrument, volume, mute and solo. It plays the whole arrangement, offers the song as a download, and keeps the file's chat with Main beside it.
- **In the song window the operator edits only the arrangement:** chords, style, which generated parts are on, each track's instrument, volume, mute and solo. Notes and lyrics have no controls there. An edit is saved through the checker; a refused edit shows the bar and chord that broke it and changes nothing.
- **RushDino draws the staff itself and plays it with a soundfont.** The app renders the staff from the `.song` file, with no notation library. Playback and audio export use a General MIDI soundfont, so each track sounds like its instrument.
- **A download is MusicXML or audio.** MusicXML, exported from the `.song` file, holds every part, so other music software can open the arrangement. Audio is the mixed song rendered with the soundfont, as WAV.
- **Routes and tools.** Songs are read and written through the Space file routes and the `space` tool; the checker will sit in front of every write of a `*.song`. Still to add: reading a song's flags, and downloading it as MusicXML or WAV.

### Arrangement

Decided, not built. It builds on [Songs and checks](#songs-and-checks).

- **Chords are a line over the melody.** Each chord is a symbol (root, quality, optional bass note) placed on a beat of a bar; it lasts until the next chord. The teammate writes chords in the same `.song` file as notes; the operator writes them in the song window.
- **Validity blocks a save.** Every chord symbol parses, sits on a beat inside a bar, and the first bar of every section starts with one. A chord outside the key is allowed.
- **Fit is flagged, not blocked.** A melody note on a strong beat that is neither in the sounding chord nor a passing step between chord tones is saved with a chord flag, like a syllable fit flag. A chord outside the key is flagged too.
- **A style turns chords into parts.** A style is data shipped with the binary: a name (such as ballad, pop or bolero), a tempo range, and a pattern per part for accompaniment, bass and drums. Code expands the chords with the chosen style into notes for each part that is on. The model never writes those notes, so changing a chord or the style regenerates them exactly.
- **The mix is per track.** Each track has a General MIDI instrument, a volume, mute and solo. The mix is saved in the `.song` file and used by playback and audio export.
- **Parts stay accompaniment.** Generated parts are never sung, carry no lyrics, and are not checked for tone or stress fit.

Why: chords and a groove are what make a melody sound like a song, and a style pattern expanded by code gives a playable arrangement without the model counting beats. Letting the operator edit only the arrangement keeps the checked melody and lyrics behind one path while making the parts quick to try. A soundfont is the smallest step from a beep to instruments that sound real.

#### Open questions

- **Turning a hummed recording into notes.**
- **Version history.** Whether a song keeps earlier versions beside its file, and how one is restored.
- **Importing a MusicXML file written elsewhere.**
- **Which soundfont and player.** Size, licence and whether playback needs a library are not settled; any choice goes through dependency vetting.
- **MP3 export.**
- **Which styles ship first.**

Why: a model writes plausible melodies and lyrics but cannot be trusted to count beats or to hear a tone fight a note, so code owns every rule that has a right answer and the model owns the choices that do not. Blocking only on validity keeps a deliberate artistic exception possible while guaranteeing that what is stored can always be drawn and played. Writing a compact note list keeps drafts cheap in tokens. Drawing the staff in-house is affordable because only one part is sung and the others are generated, and it keeps the app free of a notation library. Every edit, from chat or the screen, passes the same checker, so no second write path can store an unchecked song; a window per song gives each song the room an editor layout needs.

Related: [Spaces](spaces.md#files-and-kinds).

## Code

| Path | Holds |
| --- | --- |
| `crates/server/src/spaces/kinds.rs` | The `song` kind and the empty `.song` v1 template |
| `crates/server/src/agent_tools/spaces.rs` | The `space` tool, which describes the `.song` format to bots |
