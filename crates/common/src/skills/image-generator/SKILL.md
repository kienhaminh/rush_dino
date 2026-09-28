---
name: image-generator
description: Generate images from text with the image tool, choosing prompts, dimensions and OpenAI, Antigravity or Gemini routing. Use for requested illustrations, photos, icons, backgrounds and image variations.
metadata:
  category: creative
  tags: image, generate, art, visual
---

# Image Generator

Use the single `image` tool. If it is not loaded, discover it with `tool_search`.
The adapters currently accept text prompts, not existing images for editing.

## Choose the provider

Default to `provider: "auto"`. Each call tries OpenAI OAuth through Codex first,
then Google sign-in through Antigravity, then Gemini with an API key. It skips
unavailable backends and proceeds after authentication or quota failures. It
stops after the first successful image; each backend is attempted at most once.

Use an explicit provider when the user chooses an account/backend, requests a
comparison, or needs Gemini's API dimension controls:

| Value | Connection | Dimension controls |
|---|---|---|
| `codex` | OpenAI OAuth in RushDino and installed Codex CLI | Resolution and ratio are prompt requests; the backend chooses final dimensions. |
| `antigravity` | Installed `agy` CLI signed in with Google | Resolution and ratio are prompt requests; the backend chooses final dimensions. |
| `gemini` | Gemini API key configured in Settings | Resolution and ratio are passed as API parameters. |

Explicit providers never fall back. Preserve a request such as "OpenAI only" or
"Google sign-in only" even if another backend is connected. Sign-in uses account
quota; Gemini API calls use the API key's billing. Do not describe either as free
or claim one backend has better quality without comparative results.

## Prepare the call

Preserve the user's subject, style, composition and any exact text to render.
Add useful visual details without changing the request. Ask a focused question
only if a missing detail prevents a meaningful image; otherwise proceed.

- `prompt`: the complete visual description, including requested background and text.
- `filename`: a descriptive ASCII snake_case name, normally up to three words, without an extension.
- `resolution`: `1K` by default; `2K` for requested detail or print use; `4K` when requested.
- `aspect_ratio`: use the requested supported ratio, or choose a ratio suited to the output (`1:1` for square icons, `16:9` for wide scenes, `2:3` for portraits). Omit it when the format is unconstrained.

For example, "draw an orange dinosaur icon" can use:

```json
{
  "provider": "auto",
  "prompt": "A friendly orange dinosaur, flat illustration, centered square icon, clean white background",
  "filename": "orange_dinosaur_icon",
  "resolution": "1K",
  "aspect_ratio": "1:1"
}
```

Briefly state what will be generated, then call the tool without asking for
confirmation. For multiple images, call once per requested image. To compare
backends, use explicit provider values and keep the visual prompt and requested
dimensions consistent. Do not generate extra comparisons for an ordinary request.

## Present the result and handle failure

The result names the backend used and the saved image path. Show that image
using its returned absolute path. Mention fallback when it affects the user's
expectations, and do not claim exact output dimensions without checking them.

An `auto` call already performs the allowed fallback chain. Do not repeat that
chain manually when the call fails. Timeouts, failures after an image was already
generated, invalid image output, tool guard failures, permission refusals and
cancellation stop the call rather than trying
another backend. Report the failure and a relevant next step. Do not retry that
image unless the user requests another attempt. Continue other explicitly
requested images when a stop or refusal does not block the task. Never route
around a stop or refusal.
