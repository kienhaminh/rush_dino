# Native realtime Calculator benchmark

From the repository root on macOS 14 or newer, run

```sh
bash crates/desktop/tests/computer/realtime/run.sh
```

Requires Rust, Xcode command line tools, Screen Recording, Accessibility and a ChatGPT sign-in through Codex CLI. This uses subscription quota. The helper opens a separate Calculator instance in the background, verifies its process, window and display, seeds three random digits and closes only that instance when the test exits. No microphone, browser or Python runtime is used.

Desktop and this example share the Rust session, safety checks, WebRTC peer, native ScreenCaptureKit and VideoToolbox encoder. The harness invokes the native background controller for its own Calculator instance. It bypasses the server RPC and menu-bar lease. Measurements cover the desktop engine after seeding, including Codex startup and review. They exclude compiling, launching Calculator and any outer agent or gateway review.

The reviewer receives the original test request, target identity, initial window image, ordered buttons and post-click checks. Only an explicit approval can start streaming. The decision model gets a single typed instruction and window video. The random seed and expected sequence are withheld from that model. For each step it returns the visible display digits and proposed button. The controller compares both with the expected state, verifies the native frame and target, clicks one digit and checks the actual result through Accessibility. No arbitrary model text is typed. A rejection or provider error stops the run.

The experimental transport follows the [Skydive event protocol documented by opendyv](https://github.com/OttoOps/opendyv/blob/72933122f16b4f56c10b4acb452363ae868cfc13/docs/protocol.md). It uses a fixed HTTPS signaling host, no redirects, an H.264 window track, silent Opus and an ordered data channel. The service selects the video model. The reviewer uses the ChatGPT account on this Mac.

Timing fields use milliseconds. Ready time includes startup and review. Decision wait includes transport. Native time includes the post-click observation. Encoded bytes exclude packet overhead. Pointer and front app samples include manual changes and can miss changes between samples.

Set `RD_ORDERED_BUTTONS=1` when running the script to test the Desktop prompt instead. This mode tells the video model the approved button labels and requires a separate `PRESS <label>` proposal for each. The helper still verifies the Calculator display after every click. Keep these timings separate from the default visual challenge.

## Repeating a test

Set `RD_SEED=342` to use a repeatable three-digit seed or `RD_VI_REQUEST=1` to test a Vietnamese operator request. Use `RD_REVIEW_ONLY=1` to evaluate authorization on the fixture without streaming video or pressing the proposed buttons. This still submits the test image and requests for review.

## Historical measurements

[Background focus](background-focus.md), [Jev-first measurements](jev-first.md) and [the reviewer comparison](results.md) describe earlier builds. They include a retired TypeSafe review path and do not measure the current implementation.
