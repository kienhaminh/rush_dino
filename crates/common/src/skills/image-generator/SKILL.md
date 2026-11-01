---
name: image-generator
description: Generate images from text with `rushdino image generate`, choosing prompts, dimensions and OpenAI, Antigravity or Gemini routing. Use for requested illustrations, photos, icons, backgrounds and image variations.
metadata:
  category: creative
  tags: image, generate, art, visual
allowed-tools: bash read
---

# Image Generator

Generate each image with one `rushdino image generate ... --json` call in `bash`.
A call can take minutes: give the `bash` call `timeoutSeconds` of 200 or more.
The backends accept text prompts, not existing images for editing.

## Choose the backend

Default to no backend flag (auto). Each call tries OpenAI OAuth through Codex first,
then Google sign-in through Antigravity, then Gemini with an API key. It skips
unavailable backends and proceeds after authentication or quota failures. It
stops after the first successful image; each backend is attempted at most once.

Name a backend when the user chooses an account, requests a comparison, or needs
Gemini's API dimension controls:

| Flag | Connection | Dimension controls |
|---|---|---|
| `--codex` | OpenAI OAuth in RushDino and installed Codex CLI | Resolution and ratio are prompt requests; the backend chooses final dimensions. |
| `--antigravity` | Installed `agy` CLI signed in with Google | Resolution and ratio are prompt requests; the backend chooses final dimensions. |
| `--gemini` | Gemini API key configured in Settings | Resolution and ratio are passed as API parameters. |

A named backend never falls back. Preserve a request such as "OpenAI only" or
"Google sign-in only" even if another backend is connected. Sign-in uses account
quota; Gemini API calls use the API key's billing. Do not describe either as free
or claim one backend has better quality without comparative results.

## Prepare the call

Preserve the user's subject, style, composition and any exact text to render.
Add useful visual details without changing the request. Ask a focused question
only if a missing detail prevents a meaningful image; otherwise proceed.

- `--prompt`: the complete visual description, including requested background and text.
- `--name`: a descriptive ASCII snake_case name, normally up to three words, without an extension.
- `--resolution`: `1K` by default; `2K` for requested detail or print use; `4K` when requested.
- `--aspect-ratio`: the requested supported ratio (`1:1`, `2:3`, `3:2`, `3:4`, `4:3`, `4:5`, `5:4`, `9:16`, `16:9`, `21:9`), or one suited to the output (`1:1` for square icons, `16:9` for wide scenes, `2:3` for portraits). Omit it when the format is unconstrained.

For example, "draw an orange dinosaur icon" can use:

```bash
rushdino image generate --prompt "A friendly orange dinosaur, flat illustration, centered square icon, clean white background" --name orange_dinosaur_icon --resolution 1K --aspect-ratio 1:1 --json
```

Briefly state what will be generated, then run it without asking for
confirmation. For multiple images, run once per requested image. To compare
backends, name each backend and keep the visual prompt and requested
dimensions consistent. Do not generate extra comparisons for an ordinary request.

## Present the result and handle failure

The JSON result names the backend used (`provider`), the saved image `path`, and
`fallback` reasons for skipped backends. Show that image using its absolute path.
Mention fallback when it affects the user's expectations, and do not claim exact
output dimensions without checking them.

An auto call already performs the allowed fallback chain. Do not repeat that
chain manually when the call fails. Timeouts, failures after an image was already
generated, invalid image output, permission refusals and cancellation stop the
call rather than trying another backend; the command exits non-zero with the
reason on stderr. Report the failure and a relevant next step. Do not retry that
image unless the user requests another attempt. Continue other explicitly
requested images when a stop or refusal does not block the task. Never route
around a stop or refusal.
