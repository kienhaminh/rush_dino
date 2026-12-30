# Default Jev-first review and background focus

## Setup

Each attempt used a new macOS Calculator instance with three starting digits and three requested background Accessibility presses. The Rust example uses the same session as Desktop, including live Jev review, conditional Terra review, ChatGPT WebRTC signaling, H.264 video and streamed commands. The helper verifies each display and does not synthesize mouse or keyboard events. The reviewer override was unset. The 526 request was Vietnamese. The other requests were in English. The video model was given the ordered button labels.

When the reviewed frame expires before streaming, the client can request one fresh review if the same window, geometry and entire accessibility snapshot match. It never retries a click. Times in milliseconds cover the desktop session after 12 seconds of fixture settling. They exclude launching and seeding Calculator, server routing, gateway review, the menu-bar lease and the outer chat agent. Ready includes review and WebRTC authentication. Jev time can overlap authentication. Missing video timestamps cause commands to be rejected and requested again. Interrupted runs can have partial results.

## Final build

All five attempts completed with 15 verified presses. Median session time was 8,297 ms and mean time was 8,992.6 ms. Four requests received a direct Jev decision. The Vietnamese request went to Terra. The isolated Calculator was never the foreground app in 6,120 samples.

An additional fault-injection run returned a stale signal at the first frame check before streaming while leaving the Calculator and model calls real. The engine obtained a fresh observation, reviewed it again and completed 671 → 671234 in 8,024 ms, with no duplicate press. This separate run is excluded from the table and summary.

| Seed | Display or stop | Total | Jev | Review total | Re-reviewed | Terra | Ready | Frames | Untimed proposals | Pointer changes* | Other app* | Target front* | Samples |
|---|---|---:|---:|---:|---|---|---:|---:|---:|---:|---:|---:|---:|
| 526 | 526789 | 12009 | 353 | 5786 | false | true | 8669 | 35 | 0 | 30 | 0 | 0 | 1344 |
| 824 | 824567 | 9215 | 283 | 283 | false | false | 6283 | 38 | 0 | 931 | 657 | 0 | 1270 |
| 671 | 671234 | 7770 | 322 | 322 | false | false | 5265 | 34 | 0 | 0 | 552 | 0 | 1164 |
| 342 | 342345 | 7672 | 279 | 279 | false | false | 4891 | 37 | 0 | 0 | 39 | 0 | 1154 |
| 918 | 918901 | 8297 | 250 | 250 | false | false | 4381 | 49 | 2 | 0 | 0 | 0 | 1188 |

* The monitor samples the system pointer and foreground PID about every 20 ms, including setup. Pointer and other app columns count samples that differed from startup, including manual changes. Target front counts samples with the isolated Calculator in front. Samples can miss brief transitions and cannot establish who caused a change.

## Step timings

| Seed | Decision waits including transport (ms) | AX clicks with observation (ms) |
|---|---|---|
| 526 | 790, 266, 85 | 347, 194, 217 |
| 824 | 696, 478, 193 | 248, 438, 206 |
| 671 | 753, 203, 278 | 195, 150, 185 |
| 342 | 959, 242, 387 | 193, 153, 216 |
| 918 | 712, 1762, 170 | 231, 180, 196 |

## Diagnostics before the final build

ScreenCaptureKit showed RGB differences of 7 near the inactive title buttons and in the surrounding title bar. The previous comparison rejected differences over 6 across more than a caret-sized region. Live realtime trees now use Accessibility window button bounds to derive a narrow title area with a 10-level threshold. Content keeps the original limit and exact post-action comparisons are unchanged. Changes to the window, target, secure input or control lease still stop execution.

An initial WebRTC probe timed out during connection. The first attempted Vietnamese launch in the diagnostic build produced no measurement and was repeated separately. The following rows are diagnostic data and are excluded from final build timings.

| Stage | Seed | Result | Total ms |
|---|---|---|---:|
| Button bounds | 671 | 671234 | 8937 |
| Button bounds | 918 | 918901 | 11417 |
| Button bounds | 526 | Window changed or control stopped |  |
| Button bounds | 342 | 342345 | 9143 |
| Button bounds | 824 | Window changed or control stopped |  |
| Post-click observation | 824 | 824567 | 8082 |
| Post-click observation | 671 | Window changed or control stopped |  |
| Post-click observation | 918 | 918901 | 7536 |
| Post-click observation | 342 | Window changed or control stopped |  |
| Post-click observation | 526 | 526789 | 9939 |
| Title tint | 671 | 671234 | 10115 |
| Title tint | 342 | 342345 | 14128 |
| Title tint | 918 | 918901 | 7729 |
| Title tint | 526 | Window changed during review |  |
| Title tint | 824 | Window changed during review |  |
