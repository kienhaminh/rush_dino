---
title: "Music Space"
description: "Planned: the first Space, a songwriting teammate whose melody and lyrics are checked by code."
---

`music` is the first Space. The operator asks Main for a song; Main delegates to a songwriting teammate, which composes a melody and its lyrics in Vietnamese or English and checks them before it answers.

- **A song is one voice:** a key, a meter, a tempo, one line of notes, lyrics attached note by note, and sections such as verse and chorus.
- **The teammate writes through tools.** It passes a compact list of notes with their syllables; code checks it and stores the song as MusicXML.
- **Code checks every rule that has a right answer.**
  - *Validity blocks a save:* full bars, pitches in the key, a singable range, a syllable on every sung note.
  - *Fit is flagged:* a Vietnamese syllable whose tone moves against the melody, or an English word whose stressed syllable sits on a weaker beat than an unstressed one. Flags are saved with the song, and the teammate names them in its answer.
- **Every save is a new version.** An old version can be restored.
- **One read-only screen** lists songs, draws the staff with lyrics under the notes and flags marked, plays the melody, and shows versions. Changes go through chat.
- **Switched on by the operator** in `[spaces]` in `config.toml`. Off, the teammate, skill, tools and screen are hidden and the songs are kept.

## How a song is written

```mermaid
flowchart LR
    O[Operator] -->|asks in chat| M[Main]
    M -->|delegates| S[Songwriter]
    S -->|notes and syllables| C[Checker]
    C -->|refusal or flags| S
    C -->|valid draft| V[(Versions, as MusicXML)]
    S -->|song and remaining flags| M
    M -->|one answer| O
    V --> W[Music screen: staff, playback, versions]
```

## Status

Not built. It follows the Space contract, the `/api/spaces` list route and the `[spaces]` switch, none of which is built either.

Open, for the operator to decide:

- Turning a hummed recording into notes.
- What `music` publishes as Shared records.
- Importing a MusicXML file written elsewhere.

## Rules

### The music Space writes single-voice songs that code checks

Decided, not built. It is built after the Space contract of [The Space contract](spaces.md#the-contract).

- **What it does.** A songwriting teammate composes a melody and its lyrics, in Vietnamese or English. The operator asks Main; Main delegates to the teammate.
- **A song is one voice.** It has a key, a meter, a tempo, one line of notes, lyrics attached note by note, and named sections such as verse and chorus. It has no chords and no second part.
- **The teammate writes through Space tools, never as MusicXML text.** It passes a compact list of notes, each with a pitch, a duration and its syllable. Code checks the list, then writes and stores MusicXML. A song is therefore always a file other music software can open, and a malformed one is never stored.
- **Validity blocks a save.** Every bar holds exactly its meter, every pitch belongs to the declared key, the line stays inside the song's vocal range, and every sung note carries a syllable. A draft that breaks one of these is refused with the bar and note that broke it.
- **Fit is flagged, not blocked.** A syllable whose tone or stress fights its note is saved with a flag. The teammate must name the remaining flags in its answer, and the operator decides whether to keep or change them.
- **Vietnamese fit reads the tone from the written syllable.** Tones have a height: sắc and ngã are high, ngang is mid, hỏi is low-mid, huyền and nặng are low. Between two neighbouring syllables of one phrase, the melody must not move against the tones: a higher tone on a lower note, or a lower tone on a higher note, is a clash. Two different heights on the same pitch is a weak fit. When one syllable is sung over several notes, a rising tone (sắc, ngã, hỏi) must not fall and a falling tone (huyền, nặng) must not rise.
- **English fit reads stress from a pronunciation dictionary.** In a word of several syllables, the stressed syllable must not sit on a weaker beat than an unstressed syllable of the same word. One-syllable words are free. A word the dictionary does not hold is reported as unchecked, never guessed.
- **The dictionary is data shipped with the binary:** the CMU Pronouncing Dictionary. It is the one thing `music` takes from outside; RushDino cannot author it.
- **Every save is a new version.** Versions are append-only. Restoring an old one saves it again as the newest.
- **The Space has one read-only screen.** It lists songs, draws the staff with lyrics under the notes and the flagged syllables marked, plays the melody, and shows and restores versions. Every change to a song goes through chat, so there is one write path and it always passes the checker.
- **RushDino draws and plays the song itself.** The web app renders the staff from the MusicXML RushDino wrote and plays the notes with the browser's audio synthesis. It adds no notation or audio library, and it reads only the subset of MusicXML that RushDino writes.
- **Routes.** The Space's tools reach only its teammate. The operator's routes list songs, read a version with its flags, and restore a version.

#### Open, for the operator to decide

- **Turning a hummed recording into notes.**
- **What `music` publishes as Shared records.** Nothing is published until a second Space needs it.
- **Importing a MusicXML file written elsewhere.**

Why: a model writes plausible melodies and lyrics but cannot be trusted to count beats or to hear a tone fight a note, so code owns every rule that has a right answer and the model owns the choices that do not. Blocking only on validity keeps a deliberate artistic exception possible while guaranteeing that what is stored can always be drawn and played. Writing through tools keeps drafts cheap in tokens. Drawing and playing in-house is affordable because a song is one voice, and it keeps the web app free of a large dependency. A read-only screen avoids a second write path that could bypass the checker.

Related rules on other pages: [The Space contract](spaces.md#the-contract).

## Where the code will start

Nothing exists yet. [Spaces](spaces.md) lists the core seams a Space connects to.
