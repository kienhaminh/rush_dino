# Jev picks the model tier and reasoning effort of each chat message

Status: accepted, amended by [0021](0021-background-runs-derive-their-model.md) and below

## Context

The chat picker makes the user choose a model and an effort for every kind of message, so a greeting and a design task run on the same model and the same depth. Jev already ranks tools and judges shell commands from a short text; it can also say how hard a message is.

## Decision

- **A setting, off by default.** `agent.model_selection` is `manual` (default) or `auto`, set in Settings or the chat picker. Manual runs the model and effort picked in the picker, as before.
- **Auto asks Jev two choice questions** about the message (cut to 4000 characters): the tier (`fast`, `balanced`, `deep`) and the reasoning effort (`low`, `medium`, `high`). The tier resolves to a model of the profile selected for the chat turn through `tier.rs`, so it never crosses providers and a local profile keeps its one model; the effort applies to that turn only.
- **Anything else uses the default.** No TypeSafe key, an error, no answer within two seconds, a missing choice or a value outside the lists above uses the selected provider's seed model and effort; nothing is guessed. Background runs use the explicit background model (ADR 0020).
- **The app says so.** The picker and Dino panel show Auto, and a warning in place of it while the TypeSafe key is not set.
- **What leaves the machine.** The message text (4000 characters), with no tools, files or history.

## Consequences

- Each Main chat message waits up to two seconds for Jev in auto mode.
- The tier thresholds are Jev's; `jev_routing.json` from `jev_calibration::jev_routes_easy_and_hard_messages_to_different_tiers` with a real key shows where it puts easy and hard messages.
- Auto does not cover Project PM inbox turns, Workflow nodes or Agents with a pinned model or tier.

## Amendment (ADR 0021)

"Background runs use the explicit background model (ADR 0020)" no longer holds: background runs use the provider of the last chat pick, and Jev picks their tier and effort as it does here. Everything else stands.

## Amendment: auto by default

`agent.model_selection` now defaults to `auto`, and the unused `active_provider`
config key is gone: the provider comes from the profile picked for the run, and
Jev picks the tier and effort of each message within it. Without a TypeSafe key
auto behaves as before, using the profile's seed model. Picking a model in a picker
still switches to `manual`. `rushdino configure --typesafe-key` sets the key on a
headless install.
