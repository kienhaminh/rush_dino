---
title: "Music"
description: "Planned: the first Space, a songwriting teammate whose melody, lyrics and simple arrangement are checked by code."
---

`music` is the first Space. The operator asks Main for a song; Main delegates to a songwriting teammate, which composes a melody and its lyrics in Vietnamese or English, arranges it simply with chords, a style, bass and drums, and checks it before it answers. The operator can also change the arrangement on the song screen.

<Info>**Status:** Not built. The Space contract (`crates/space`), `/api/spaces` routes, and `[spaces]` switch are built; only `music` itself is not built. Open questions are listed under the rule below.</Info>

## How a song is written

```mermaid
flowchart LR
    O[Operator] -->|asks in chat| M[Main]
    M -->|delegates| S[Songwriter]
    S -->|notes, syllables, chords, style| C[Checker]
    E[Operator on the song screen] -->|chords, style, mix| C
    C -->|refusal or flags| S
    C -->|valid draft| G[Part generator]
    G --> V[(Versions, as MusicXML)]
    S -->|song and remaining flags| M
    M -->|one answer| O
    V --> L[Songs screen: pick a song]
    L --> W[Song screen: staff, tracks, mix, playback, versions]
```

## Rules

### Songs and checks

Decided, not built. It builds on the Space contract (`crates/space`), `/api/spaces`, and `[spaces]` switch described in [The Space contract](spaces.md#the-contract).

- **What it does.** A songwriting teammate composes a melody and its lyrics, in Vietnamese or English. The operator asks Main; Main delegates to the teammate.
- **A song is one sung voice and an optional arrangement.** The voice has a key, a meter, a tempo, one line of notes, lyrics attached note by note, and named sections such as verse and chorus. The [arrangement](#arrangement) adds chords, a style, generated parts and a mix; the voice stays the only sung part.
- **The teammate writes through Space tools, never as MusicXML text.** It passes a compact list of notes, each with a pitch, a duration and its syllable. Code checks the list, then writes and stores MusicXML. A song is therefore always a file other music software can open, and a malformed one is never stored.
- **Validity blocks a save.** Every bar holds exactly its meter, every pitch belongs to the declared key, the line stays inside the song's vocal range, and every sung note carries a syllable. A draft that breaks one of these is refused with the bar and note that broke it.
- **Fit is flagged, not blocked.** A syllable whose tone or stress fights its note is saved with a flag. The teammate must name the remaining flags in its answer, and the operator decides whether to keep or change them.
- **Vietnamese fit reads the tone from the written syllable.** Tones have a height: sắc and ngã are high, ngang is mid, hỏi is low-mid, huyền and nặng are low. Between two neighbouring syllables of one phrase, the melody must not move against the tones: a higher tone on a lower note, or a lower tone on a higher note, is a clash. Two different heights on the same pitch is a weak fit. When one syllable is sung over several notes, a rising tone (sắc, ngã, hỏi) must not fall and a falling tone (huyền, nặng) must not rise.
- **English fit reads stress from a pronunciation dictionary.** In a word of several syllables, the stressed syllable must not sit on a weaker beat than an unstressed syllable of the same word. One-syllable words are free. A word the dictionary does not hold is reported as unchecked, never guessed.
- **The dictionary is data shipped with the binary:** the CMU Pronouncing Dictionary. It is the one thing `music` takes from outside; RushDino cannot author it.
- **Every save is a new version.** Versions are append-only. Restoring an old one saves it again as the newest.
- **The Space has two screens.** The melody and lyrics change only through chat. The arrangement also changes on the song screen. Both paths save through the same checker, so nothing reaches a version unchecked.
- **The songs screen picks a song.** It shows every song as a card with its length, language, newest version, fit-flag count, the teammate's state (working, waiting on the operator, done) and when it last changed, with search and a filter by state. Its New song button and its request box send a message to Main; neither creates a song directly.
- **The song screen shows one song.** It draws the staff with lyrics under the notes, the chord symbols above it and the flagged syllables and notes marked, lists the checks the newest save passed and the remaining fit flags, and shows the selected note's pitch, position, syllable and tone or stress, or the selected chord. A timeline under it shows sections and one track per part (melody, chords, accompaniment, bass, drums), each with its instrument, volume, mute and solo. It plays the whole arrangement, lists versions and restores one, offers the shown version as a download, and keeps the chat with Main beside it.
- **On the song screen the operator edits only the arrangement:** chords, style, which generated parts are on, each track's instrument, volume, mute and solo. Notes and lyrics have no controls there. An edit is saved as a new version through the checker; a refused edit shows the bar and chord that broke it and changes nothing.
- **RushDino draws the staff itself and plays it with a soundfont.** The web app renders the staff from the MusicXML RushDino wrote, reading only the subset RushDino writes, with no notation library. Playback and audio export use a General MIDI soundfont, so each track sounds like its instrument.
- **A download is MusicXML or audio.** MusicXML holds every part, so other music software can open the arrangement. Audio is the mixed song rendered with the soundfont, as WAV.
- **Switched on by the operator** in `[spaces]` in `config.toml`. Off, the teammate, skill, tools and screen are hidden and the songs are kept.
- **Routes.** The Space's tools reach only its teammate. The operator's routes list songs, read a version with its flags, save an arrangement edit, download a version as MusicXML or WAV, and restore a version.

### Arrangement

Decided, not built. It builds on [Songs and checks](#songs-and-checks).

- **Chords are a line over the melody.** Each chord is a symbol (root, quality, optional bass note) placed on a beat of a bar; it lasts until the next chord. The teammate writes chords through the same Space tools as notes; the operator writes them on the song screen.
- **Validity blocks a save.** Every chord symbol parses, sits on a beat inside a bar, and the first bar of every section starts with one. A chord outside the key is allowed.
- **Fit is flagged, not blocked.** A melody note on a strong beat that is neither in the sounding chord nor a passing step between chord tones is saved with a chord flag, like a syllable fit flag. A chord outside the key is flagged too.
- **A style turns chords into parts.** A style is data shipped with the binary: a name (such as ballad, pop or bolero), a tempo range, and a pattern per part for accompaniment, bass and drums. Code expands the chords with the chosen style into notes for each part that is on. The model never writes those notes, so changing a chord or the style regenerates them exactly.
- **The mix is per track.** Each track has a General MIDI instrument, a volume, mute and solo. The mix is saved with the version and used by playback and audio export.
- **Parts stay accompaniment.** Generated parts are never sung, carry no lyrics, and are not checked for tone or stress fit.

Why: chords and a groove are what make a melody sound like a song, and a style pattern expanded by code gives a playable arrangement without the model counting beats. Letting the operator edit only the arrangement keeps the checked melody and lyrics behind one path while making the parts quick to try. A soundfont is the smallest step from a beep to instruments that sound real.

#### Open questions

- **Turning a hummed recording into notes.**
- **What `music` publishes as Shared records.** Nothing is published until a second Space needs it.
- **Importing a MusicXML file written elsewhere.**
- **Which soundfont and player.** Size, licence and whether playback needs a library are not settled; any choice goes through dependency vetting.
- **MP3 export.**
- **Which styles ship first.**

Why: a model writes plausible melodies and lyrics but cannot be trusted to count beats or to hear a tone fight a note, so code owns every rule that has a right answer and the model owns the choices that do not. Blocking only on validity keeps a deliberate artistic exception possible while guaranteeing that what is stored can always be drawn and played. Writing through tools keeps drafts cheap in tokens. Drawing the staff in-house is affordable because only one part is sung and the others are generated, and it keeps the web app free of a notation library. Every edit, from chat or the screen, passes the same checker, so no second write path can store an unchecked song; splitting the list from the song gives each song the room an editor layout needs.

Related: [The Space contract](spaces.md#the-contract).

## Code

Nothing exists yet. [Spaces](spaces.md) lists the core seams a Space connects to.
