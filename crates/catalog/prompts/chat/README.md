# Chat prompts

Edit the topic that owns the instruction, then rebuild the server. Keep instructions together when they apply to the same turns in the same order. Use a separate section when the audience, tool requirements or insertion point differs.

| File | When it applies |
| --- | --- |
| [Core](core.md) | Shared bot rules and chat writing style. Reply and delivery failure guidance wrap the instructions for supported chat surfaces. |
| [Desktop](desktop.md) | Direct work, evidence-first checks, skill discovery, wide chat delivery and background UI actions. |
| [Teamwork](teamwork.md) | Delegation, channel selection and board guidance for bots with team tasks, plus role, roster, assigned skills, self rules, mission siblings, assignment and handoff templates. |
| [Group](group.md) | Group tool guidance, lead/member turns and group cards. |
| [Telegram](telegram.md) | Direct message delivery, selections and cards. |
| [Space](space.md) | Project folder scope and file chat messages. |
| [Routines](routines.md) | Scheduled runs select the original chat or a private destination at admission. Quiet mode adds its own instruction. |

The [identity](templates/identity.md) templates supply bot introductions, Main defaults, greetings and onboarding. Existing profiles keep their own settings. [Context](templates/context.md) covers operator excerpts, pins, policies and selected skills. [Inbox](templates/inbox.md) and [channel](templates/channel.md) templates keep teammate handoffs, message kinds and outside messages distinct. [Repository](templates/repository.md) instructions accompany relevant tool results.

## How sections reach the model

The [build script](../../build.rs) embeds each section as a Rust string literal. For example, `chat_prompt!(desktop.skill_search)` reads the **Skill search** section in [desktop.md](desktop.md). The file stem identifies the topic, including for files under `templates/`. Use unique stems and start each section with a level-one heading of words separated by spaces. The heading and outer whitespace are stripped. Lower-level headings, internal line breaks and placeholders are preserved. In `format!` templates, escape literal braces as `{{` and `}}`.

[System prompt assembly](../../../agent/src/engine/system_prompt.rs) combines identity, personality, temperament, core rules and bot rules. [TurnContext::prepare](../../../agent/src/engine/bootstrap.rs) adds chat style for every bot, then applicable tool guides, desktop and team instructions, Space scope, pins, UI actions, reply guidance, skills, policies and channel rules. [Reply routing](../../../agent/src/conversation/reply_surface.rs) selects delivery instructions by conversation source. Keep dynamic board rows and conversation excerpts in temporary history so the system prefix stays stable.
