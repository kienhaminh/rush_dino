# Computer control benchmarks

Run from the repository root on a Mac with macOS 14 or later. These tests use synthetic frames and controls. They do not send mouse or keyboard input, capture a live desktop or call a model.

```sh
cargo test --locked -p rushdino-server --lib benchmark_computer_use_rpc -- --ignored --nocapture
bash crates/desktop/tests/computer/check.sh
```

The Rust test uses the real loopback WebSocket gateway and local tool executor with a synthetic native backend. It checks that the two paths perform the same move, click, type and Enter steps and return the same 1280×720 PNG. The original path requests a separate screenshot. The batch uses `observe=always`. Each case gets 10 warmups and 100 samples in alternating order. Repeat five times after builds finish and compare the medians of each run's median and p95.

The native benchmark compares the single-screenshot JPEG path to `after_change` on synthetic 1600×900 buffers with different strides. It changes the last pixel for the second pair of measurements. Each case gets 5 warmups and 50 samples. Byte counts refer to the base64 image field. The tests also cover stale Accessibility controls, secure input, interruption, target changes and stream cancellation.

## Apple Silicon reference run

| Component | Original median | Batch median | Original p95 | Batch p95 |
|---|---:|---:|---:|---:|
| WebSocket commands and reply | 1.456 ms | 0.652 ms | 2.079 ms | 0.891 ms |
| Identical frame | 3.325 ms | 0.216 ms | 3.814 ms | 0.373 ms |
| One pixel changed | 3.244 ms | 3.574 ms | 3.661 ms | 4.101 ms |

Identical frames avoided 180,852 bytes of base64 data. Changed frames sent the full image. Results exclude real capture startup, frame arrival, application response, network transit outside localhost, AI review and inference. These independent benchmarks cannot be added together to estimate task latency.

## Live background click on macOS

Run `bash crates/desktop/tests/computer/live-background.sh` from the repository root with Accessibility, Input Monitoring and Screen Recording available. Keep an app with an accessible text field in front. Leave the pointer and keyboard still for the measurement. The probe samples focus and pointer position about every 10 ms. It counts any manual changes too.

A separate AppKit process opens a temporary panel without activating it. The probe targets only that process and verifies a named button changes its label, the bot pointer appears and the front app, window, focused control and physical pointer stay unchanged. The panel closes automatically. The probe waits up to 30 seconds for two seconds of mouse inactivity. Exit 77 means the mouse was busy before the test or the front app did not expose focus throughout the measurement. This exercises the native desktop entry point without a model or server.
