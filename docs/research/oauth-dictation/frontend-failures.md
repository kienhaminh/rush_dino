# OAuth dictation frontend failure modes

Before implementation, the native client path can fail in these ways:

- The user denies microphone access, the machine has no input device, or the backend reports dictation unavailable. Starting must stop with an actionable message and must not erase the existing draft.
- The signed initial client request can fail, be redirected, or load an unexpected origin/path. Only the exact local client page may load; authorization headers and signed request data must never enter JavaScript, page logs, or user-visible errors.
- WKWebView can request camera, a different origin, or a non-main-frame permission. The delegate must grant only audio for the exact local origin and only during the explicit active session; no popup or external navigation may be accepted.
- Permission prompts, web content load, socket connection, SDP answer, and user cancellation can race. A generation token must make stale callbacks inert and tear down any late-created peer/socket.
- A WebKit message can be malformed, duplicated, arrive after cancellation, or carry assistant/unexpected data. Validate event shape, accept only backend user transcript messages, and never log SDP or signed transport details.
- Partial and final transcript notifications can repeat or revise text. Keep one current partial and replace it with final text so updates do not duplicate; preserve the original typed prefix and leave the complete draft available after any error.
- While capture is active or finalizing, keyboard shortcuts, return handling, and programmatic sends can bypass a disabled button. Block at the `AppStore.sendMessage` boundary; dictation must never trigger auto-send.
- A conversation can change immediately before its draft is cleared; project/Telegram navigation or composer disappearance can leave the microphone active. Cancel before destructive composer mutation and on every relevant lifecycle exit, while preserving a captured draft when navigation does not clear it.
- Stop must stop the real microphone immediately, allow the bounded backend final-transcript drain, and close after `finished`. Missing page/socket/server completion must hit a deadline and clean up all media tracks, peer, socket, and WebView state.
- Repeated clicks or a stuck controller can create more than one peer. Enforce one session and make start, finish, cancel, and shutdown idempotent.
- Permission or transport errors may contain URLs, headers, OAuth material, or protocol payloads. Show fixed actionable messages and keep secrets and raw transport data out of logs.
