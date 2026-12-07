---
title: "Tech debt"
---

Gaps shipped on purpose in the core (chat with a team: conversations, the agent runtime, providers, safety, tracing, Memory, Dreaming and the operator's app), one line each. Delete an entry when it is fixed; add the reason and the way to close it in the commit or issue that records it.

Order of work: the core first, following the adopted list in [Fast local chat](architecture.md#fast-local-chat).

## Agent runs

- **The static prompt layers use the default Anthropic cache lifetime**; the one-hour lifetime is unmeasured.

## Memory read on every chat turn

- **Recall hints and memory search match keywords via SQLite FTS5 BM25 rather than semantic similarity**, missing paraphrases without shared stemmed tokens.

## Providers and auth

- **OpenCode routing was checked against mock servers only.**
- **OpenCode Gemini models are not offered.**

## Automatic release updates

- **Release signing key awaits provisioning.** Ed25519 manifest verification (`SHA256SUMS` + `SHA256SUMS.sig`) and `RELEASE_SIGNING_KEY` workflow signing are implemented, but the repository secret and pinned verifying key in `TRUSTED_SIGNING_KEYS` have not been provisioned yet.

## Board

- **The Board reads a task's Space file from its label** (`space-file:<fileId>`), not from a task field, so a task without one is in no Space view.

## Spaces

- **A Space can sit inside another Space's folder.** Files in the inner folder show in both trees and a file chat belongs to whichever Space opened it. Closing it needs a rule on adding a folder (refuse, or offer the outer Space).
- **New entries are checked, then made.** Creating a folder or file in a Space checks its parent folder and then writes, so a link swapped in between could point the write elsewhere. Move and trash already refuse to replace. Closing it needs `openat`-style creation relative to the checked parent.
- **The shell tool's mission-folder fence checks only the command's working folder,** not paths named inside the command.

## Desktop controls

- **`gpui_component` menus miss the desktop design rules:** the `PopupMenu` surface behind dropdown and context menus (and the Select and field dropdown lists) takes no caller style, so it keeps the shared `sm` radius and the crate's popover shadow instead of `lg` + `shadow_float`. Plain menu rows are a fixed 26px (not 32px); only `PopupMenuItem::element` rows take a minimum height. Row corners (`sm` 6px) already match. Closing it needs a RushDino menu primitive or an upstream knob. Popovers and the hand-built menus (Board filter, Design files, Office slash menu) follow the desktop design rules.
- **Disabled buttons still use `gpui_component`'s faded palette instead of fading whole to 45%.** The crate replays caller style in the disabled state, so it is fixable, but the shared button helpers take only an id: they know neither the theme colours of their variant nor the disabled flag, which callers set afterwards. Closing it needs button helpers that take both. Switches and checkboxes hard-code their disabled fade inside the crate. Fields and selects (`field_disabled`) and segmented controls do follow.
- **Labelled `sm` buttons draw their icon at 12px, not 14px:** the crate sizes only the `.icon()` slot to the button size. Passing the icon as a child at 14px works but is not adopted yet.
- **No default-tier (28px, 13px text) button yet:** the crate's `.label()` text comes in 12, 14 and 16px only, so every labelled button is `sm`, and a field that shares a row with buttons uses the `sm` field (`field_control_sm`). A 13px label passed as a child on a 28px button works but is not adopted yet.
- **`gpui_component` hard-codes some motion outside the theme:** notifications (400ms) and tab indicators (200ms ease-in-out). The app uses neither yet; springs (checkbox tick, switch) settle a few ms past their 150ms response.
- **Dialogs keep `gpui_component`'s own shadow and a 1px `border` ring:** the surface takes caller style (it now paints `raised`), but the shadow is fixed in the crate, so dialogs do not use `shadow_float`.
