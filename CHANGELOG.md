# Changelog

All notable user-facing changes to RushDino are listed here. Add entries under `## Unreleased`; `scripts/release.sh` promotes them into the release heading and publishes them to both CLI and Desktop GitHub Releases.

## Unreleased

* Bots: distinguish teammates with short job titles and edit duties in Instructions
* Bots: verify saved profiles and flag conflicting edits
* Bots: each bot starts with its own Markdown identity before shared instructions
* Bots: discover skills directly and look up team context when needed
* Desktop: keep sidebar icons outlined when selected and center toolbar search fields
* Desktop: align macOS toolbar controls and use native Liquid Glass for floating tools
* Plugins: browse plugin packs in a grid that adapts to the window width
* Documents: prevent repeated lines when copying text across PDF page breaks
* Chat: verify file links automatically and open My Space or local file:// links
* Bots: replace Kanban Board and hierarchy with peer messaging, live status, and overlap warnings
* Plugins: add Plugins sidebar page, official skill packs, and streamlined built-in skills
* Desktop: align top-right header controls evenly with the window corner
* Bots: add dedicated position tags, naming validation, and a bot-management skill
* Chat: hide internal system wake rows such as system:process from transcripts
* Chat: table corner menu opens copy and CSV export options with clearer spacing below

* Video: previews sharpen sooner after scrubbing and start and replay faster
* Video: play compatible edits directly on Mac with faster reopening and smoother playhead movement
* Video: inspect cuts before playback and follow selected footage through team edits
* Video: bots check frames faster and flag changes during inspection
* Desktop: Built-in Chromium browser with pinned web comments and bot mini-threads
* CLI: target paired remote servers with `--server` and post to groups via `rushdino groups`
* Local client: bots can search and load skills installed on connected devices
* Local client: bots can inspect images, PDFs and video frames on connected devices
* Video: bots can time words, hear edited speech before export and recheck joins
* Video: bots can compare frames, cut clips and check exported videos
* Chat: sent messages stay in place instead of flashing away and rising back up

## v0.1.10 (2026-12-26)

* Desktop: only the faces of bots at work move by themselves (#560)
* Desktop: the header's round buttons are the system's own glass (#559)
* Desktop: draw what bots show in chat the way Apple does (#558)
* Desktop: one button shows and hides a chat's details (#557)
