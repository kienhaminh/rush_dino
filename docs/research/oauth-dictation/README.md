# OAuth speech-to-text verification

RushDino's macOS composer uses the connected RushDino OpenAI OAuth profile through an isolated Codex app-server and WebRTC. No separate Codex credential is used. The implementation and operator flow are described in [dictation.md](../../dictation.md).

## Observed protocol

Codex 0.157.1 accepted external OAuth and V3 WebRTC with `outputModality: "audio"`. V3 with text output failed before returning SDP. The peer mounts muted remote audio to keep media processing active; assistant speech is not played.

The synthetic WAV says “Hello RushDino”. The input-only app-server notifications were `thread/realtime/transcript/delta` and `thread/realtime/transcript/done`, with an explicit `role: "user"` and `threadId`. Assistant transcript notifications also appeared and were excluded. Audio travelled only through the WebRTC media track, without `appendText` or `appendAudio`, tools, approvals or handoffs.

`local/result.json` verifies non-silent decoded audio through a local WebRTC loopback. `live/result.json` records the first, unsupported text-modality attempt. `live-audio/result.json` preserves the second attempt's original strict result: its exact-text assertion failed because the recognized text was ` Hello Rush Dino`, with different spacing and punctuation. `functional-verification.json` records the successful normalized phrase recognition separately. The original browser-cleanup flag was measured after Playwright had exited; the probe now closes the browser before stopping Playwright, and production integration verifies cleanup separately.

## Reproduce the production checks

Use Python 3.11+ with `aiohttp` and Playwright installed, Chrome, Codex CLI, and a connected OpenAI OAuth profile in `~/.rushdino`. Build the server first. The scripts never request the physical microphone.

```sh
RUSTC_WRAPPER= cargo build -p rushdino-server -p rushdino-supervisor
python3 scripts/research/oauth-dictation-e2e.py --local-only --out docs/research/oauth-dictation/page-e2e.json
python3 scripts/research/oauth-dictation-e2e.py --audio docs/research/oauth-dictation/input.wav --out docs/research/oauth-dictation/integration-e2e.json
RUSTC_WRAPPER= cargo test -p rushdino-server --test it dictation:: -- --test-threads=2
```

The live production check snapshots only the RushDino access token into a temporary runtime, signs the production page and socket requests, injects the synthetic audio track into the production browser page, and requires a user transcript and orderly finish, stopping immediately after speech ends. The immediate-stop regression recorded in `immediate-stop-before-fix.json` returned partial transcript text without its final marker; Increasing the wait and keeping a stable outgoing track did not produce the final marker (`stable-track-prototype.json`). Explicit `session.close` over the events data channel did (`close-prototype.json`). The production page now stops physical capture immediately, sends a short silence tail and explicit close, and keeps the peer alive during the bounded transcript drain. The backend preserves all final utterances and reports incomplete finalization if pending text remains. It verifies the microphone track ends before finalization, no agent run starts, and source credentials remain unchanged. It does not refresh or modify the operator's credential. Browser JavaScript receives neither OAuth nor HMAC credentials.

The server E2E fixture covers cumulative Unicode drafts, exclusion of assistant text, final transcript notifications queued during stop, invalid signaling, authentication, concurrency, protocol errors, oversized input, stalled helpers and disconnect cleanup. Additional cases cover delayed final text, an earlier utterance finishing before the last phrase and a missing final marker. Its repeatable artifact is `server-e2e.json`. `native-ui-e2e.json` records a separate isolated-app check of the visible microphone button, unavailable-state handling and Unicode draft preservation; `app-smoke.json` records the bundled app smoke check. `app-launch-smoke.json` records the controlled launch failure and successful retry after integration with the dev splash state. A fake executable installed under a `.codex/packages` path proves that exact executable access does not allow reading sibling fake credentials.

## Limits

The controlled English sample establishes input transcription and integration behavior, not Vietnamese recognition quality, physical microphone permission or capture on a particular Mac, subscription quota behavior, successful OAuth refresh persistence under concurrent edits, or a supported public API contract. Codex realtime is experimental and may change. The native no-OAuth path was exercised in the bundled app; WKWebView permission/cancellation and draft callback ordering during physical capture remain a manual verification limit. Physical microphone capture and recognition should be checked manually using the composer; automated verification deliberately uses synthetic audio.
