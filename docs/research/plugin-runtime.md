# Plugin runtime: Rust to WASM component or sandboxed subprocess

Research for [#211](https://github.com/kienhaminh/rush_dino/issues/211), part of map [#208](https://github.com/kienhaminh/rush_dino/issues/208). Checked 2026-09-27.

## Question

Which runtime runs a Plugin's executable Contributions (Extension points B–F: tools, knowledge sources, channels, hooks, verifiers/evaluators, triggers, Plan node types), given the operator wants RushDino to author them in Rust:

- **WASM**: Rust compiled to a WASM component (`wasm32-wasip2`), hosted in-process by wasmtime, one WIT world per Extension point; or
- **Subprocess**: a native Rust binary run under the Seatbelt profile from `crates/agent/src/seatbelt.rs`, speaking JSON-RPC over stdio (MCP-like).

And should Plugins be Rust-only or polyglot?

## Answer in one paragraph

Both options are very likely fast enough once the instance is long-lived. Wasmtime quotes ~10 ns for a guest-to-host call; no primary source found quantifies host-to-guest entry into a component, and the canonical-ABI copy comes on top. The measured stdio round trip to a confined child is ~5 µs. LLM and tool calls take hundreds of milliseconds. Latency only decides the case of spawning per call (~10.6 ms per confined `exec`). What separates them is permission enforcement and Trials: a WASM component has no ambient authority, so the manifest's fs, network and secret permissions become exactly the capabilities the host links in, its imports can be read statically at install, it cannot spawn processes, and its HTTP goes through a host hook that can record and replay Trial fixtures. A Seatbelt child reads the whole disk unless paths are listed as unreadable, can spawn descendants that escape the call (#141 NO-GO), can only allow network to `*` or `localhost` (no per-host rule), and relies on `sandbox-exec`, which Apple marks deprecated. **Recommendation: WASM components by default, Rust-only for authoring, with the subprocess kept as a later escape hatch in a higher risk tier for Contributions that WASI cannot serve.** Conditions are listed at the end.

## Local context (origin/dev at 311d7049)

- `crates/agent/src/seatbelt.rs` runs `sh -c` under `/usr/bin/sandbox-exec -p <profile>`: `(deny default)`, allows `process-fork`, `process-exec*`, and `file-read*` everywhere except `unreadable` roots; writes only under `writable` roots; no network rule, so network is denied. Each command runs in its own process group, killed on exit or timeout.
- `crates/server/src/mcp_manager.rs` speaks MCP over **HTTP/SSE only**. There is no stdio transport and no process supervision; a subprocess Plugin runtime would be new code (spawn, restart, backpressure, framing), not reuse.
- ADR 0007: Trials run on a copied workspace and a temporary RushDino home; Seatbelt confines child-process writes to them; in-process tools stay confined because they resolve paths against the copy; `web_fetch`/`web_search` responses are recorded per input and replayed; `bash` has no network; nothing may outlive a tool call because #141 (finding and stopping escaped descendants) is NO-GO.
- #209: hooks may observe, veto and modify on every LLM or tool call; evaluators are Plugins; Plugins are local only and preferably Rust.

## Findings

### 1. Latency of synchronous hooks

| Measure | WASM (wasmtime) | Seatbelt subprocess |
| --- | --- | --- |
| Warm call, long-lived instance | Guest-to-host call "as little as 10 nanoseconds" [BA-2023]. A hook is the opposite direction (host into guest); no primary source found quantifies that entry for components, so treat it as unmeasured. Component calls add canonical-ABI lifting/lowering, which copies strings and lists across the boundary [CABI], so cost grows with payload size (a memcpy, µs for 100 KB). | Stdio line round trip to a long-lived confined child: **median 5.4 µs, p99 35.7 µs** (unconfined: 5.2 / 67.9 µs) [LOCAL]. Add JSON encode/decode on both sides. |
| Cold start | Instantiation with the pooling allocator and copy-on-write heap init: **~5 µs** for SpiderMonkey.wasm, down from ~2 ms eager [BA-2022]. Compilation happens once: `Engine::precompile_component` / `Component::serialize` produce an artifact loaded with `Component::deserialize_file` [WT-COMP], so compile can move to install time. | `exec` of `/usr/bin/true`: **median 2.56 ms** plain, **10.58 ms** under `sandbox-exec` with the seatbelt.rs profile (p95 6.77 / 14.63 ms) [LOCAL]. A real Rust binary adds its own startup. |
| Fresh instance per call | Affordable (µs), so each hook call can get clean state. | Not affordable for per-call hooks (~10 ms × every LLM and tool call); needs a long-lived process and therefore state that persists across calls and Trials. |

Scale: one LLM turn is hundreds of ms to seconds; either option's warm path is under 0.1 ms. Latency rules out spawn-per-call for subprocesses, nothing else.

### 2. Sandbox strength and permission enforcement

| Permission | WASM | Seatbelt subprocess |
| --- | --- | --- |
| Filesystem | Capability-based: "applications can only access files and directories they've been given access to" [WT-SEC]; `WasiCtxBuilder::preopened_dir(host, guest, perms)` grants exactly the declared roots [WASI-CTX]. No reads outside preopens. | Profile allows `file-read*` everywhere; reads must be denied root by root (`unreadable`). Locally, adding `~/.rushdino` to `unreadable` made `ls ~/.rushdino` fail with "Operation not permitted" [LOCAL], so `credentials.toml` can be hidden, but `~/.ssh`, browser profiles, etc. stay readable unless listed. |
| Network | No socket address is reachable by default ("all addresses are denied by default"), `allow_ip_name_lookup` is off by default, and `socket_addr_check` filters every address [WASI-CTX]. Outgoing `wasi:http` requests go through `WasiHttpHooks::send_request`, which the host implements [WT-HTTP], so a per-host allowlist, metering and fixtures are one host function. | Current profile denies all network (`curl` fails with "Could not resolve host") [LOCAL]. SBPL network filters accept only `*` or `localhost` as the host: both `(remote ip "example.com:443")` and `(remote ip "93.184.215.14:443")` are rejected with "host must be * or localhost in network address" [LOCAL]. So the choices are all hosts (optionally by port) or none; a per-host allowlist means allowing only `localhost` and forcing the Plugin through a host-run proxy. |
| Secrets | Only what the host passes: `env()` / a host-implemented WIT `secrets` interface [WASI-CTX]; the guest cannot read `credentials.toml`. | Env vars or stdin; the child must also be prevented from reading `credentials.toml` by the `unreadable` list. |
| Processes | No process-spawn interface exists in WASI 0.2; the guest cannot start a descendant. | Profile allows `process-fork` and `process-exec*`; descendants can outlive the call (#141 NO-GO, ADR 0007 Limits). |
| Resource limits | Epoch interruption for deadlines ("faster execution… up to 2-3x" vs fuel), fuel when deterministic limits are needed [WT-CFG]; `StoreLimits`/pooling caps memory, and pooled memories cannot grow past their limit [WT-CFG]. | Wall-clock timeout and `killpg` (already in seatbelt.rs); memory/CPU caps need `setrlimit`, not present today. |
| Inspect at install | `Component::component_type()` lists imports and exports before instantiation [WT-COMP]; the harness can diff imports against the manifest and refuse extras. | A native binary's behavior cannot be checked statically; only the profile constrains it. |
| Mechanism status | Wasmtime is the Bytecode Alliance reference runtime, 49.0.1 released 2026-09-24 [WT-CFG]. | `man sandbox-exec` on macOS 26.5.2: "The sandbox-exec command is DEPRECATED. Developers who wish to sandbox an app should instead adopt the App Sandbox" [LOCAL]. It still ships and Chromium confines its processes with the same `sandbox(7)` Seatbelt policies [CHROMIUM], but Apple offers no supported per-child replacement. |

### 3. Crash isolation from `rushdino-server`

- **WASM in-process**: a guest trap (panic, OOB, unreachable) returns an error to the host call; the Rust target compiles with `-Cpanic=abort` by default, which becomes a trap, not a host abort [RUST-P2]. Wasmtime's API is built so it "won't segfault when using its public API", with guard regions and CFI as defense in depth [WT-SEC]. Residual risk: a wasmtime bug shares the server's address space. If that risk is judged too high, the same components can run in a separate `rushdino-plugin-host` process under Seatbelt, paying ~5 µs per call (§1) and keeping every other WASM property.
- **Subprocess**: OS isolation; a crash is an exit code. Needs supervision (restart, backoff, health) that does not exist today (§ local context).

### 4. Networking and async maturity

- `wasm32-wasip2` is Tier 2 since Rust 1.82 (2024-10-17), installable with `rustup target add wasm32-wasip2` [RUST-BLOG]; std is supported, panics abort, not tested in CI upstream [RUST-P2].
- WASI 0.2 provides `wasi:sockets` and `wasi:http`. WASI 0.3.0 (native `async func`, `stream<T>`, `future<T>`) shipped 2026-06-11 and 0.3.1 on 2026-08-11; Wasmtime 46+ enables 0.3 by default [WASI-ROADMAP].
- Guest-side Rust async is the weak spot. Tokio supports only `sync`, `macros`, `io-util`, `rt`, `time` on WASM without `tokio_unstable`, and even then cannot create sockets from inside WASM [TOKIO]; so reqwest/hyper-on-tokio do not work as-is. The Bytecode Alliance's `wstd` 0.6.8 (2026-07-22) supplies an async runtime, HTTP client/server, TCP and timers for `wasm32-wasip2` [WSTD]. `wasm32-wasip3` is still Tier 3 on stable, with its std importing WASIp2 APIs for now [RUST-P3]; promotion to Tier 2 is tracked for Rust 1.100 [RUST-P3-T2].
- Practical consequence: Plugin code must be written against `wstd` (or plain sync code calling host-provided WIT functions), not the tokio ecosystem. Extension points whose contract is a request/response hook, verifier, evaluator or tool fit easily; a Channel holding a long-lived socket or websocket, or a Knowledge source needing a native library (e.g. a database driver with C deps), is where WASM gets hard.

### 5. Fit with Trials (ADR 0007)

| Concern | WASM | Seatbelt subprocess |
| --- | --- | --- |
| Copied workspace and home | Preopen the Trial's copy and home instead of the live ones; nothing else is visible. Same code path live and in Trials. | Spawn with the Trial's roots as `writable`; reads of the real machine remain (ADR 0007 Limits). A long-lived process started for live work must not serve a Trial, so each Trial needs its own process (10 ms+ plus warmup). |
| Web fixtures | Record/replay is a `send_request` implementation keyed per input [WT-HTTP]. | Needs a recording proxy, or network denied in Trials. |
| Nothing outlives the call | Guaranteed: no spawn; instance dropped with the Store. | Not guaranteed (#141 NO-GO). |
| Spend/kill switch | Host functions are the only way to reach LLMs, so metering by `experiment` origin and the kill switch apply at the boundary; epoch interruption stops a running guest. | Same only if the child has no network and calls back to the server for everything, which makes it a WASM-like capability protocol over JSON-RPC anyway. |
| Per-Trial state | Fresh instance per Trial for µs. | Fresh process per Trial for ms. |

### 6. Rust-only vs polyglot

- A WIT world is language-neutral: components can also be built from Python (`componentize-py`), JS (`jco`), Go (TinyGo), C/C++, C# and MoonBit [CM-LANG], so WASM is polyglot at the boundary for free and the host does not change.
- Rust-only is still the better **authoring policy** for the first release: one toolchain to provision (`rustup target add wasm32-wasip2`, `cargo component`/`wit-bindgen`), one authoring skill for RushDino to follow, one set of lints and static checks in the inspect step, and small binaries (interpreted-language components embed an interpreter). Because the runtime is language-neutral, opening to other languages later is a policy change, not a runtime change.
- For the subprocess option, polyglot means arbitrary native executables and interpreters, each with its own dependency tree and sandbox needs; the inspect step can check even less.

## Comparison summary

| Criterion | WASM component (wasmtime, in-process) | Seatbelt subprocess (JSON-RPC stdio) |
| --- | --- | --- |
| Warm hook call | ~10 ns guest-to-host quoted; host-to-guest unquantified, plus payload copy | ~5 µs + JSON (measured) |
| Cold start | ~5 µs instantiate (precompiled at install) | ~10.6 ms confined exec, more for a real binary |
| Permission enforcement | Capability grants match the manifest; imports checked at install; no spawn | Deny-list reads, network all-or-localhost, can spawn, deprecated CLI |
| Crash isolation | Traps are errors; shares address space with the server | Full OS isolation; needs new supervision code |
| Networking/async | `wasi:http`/`wasi:sockets` fine; tokio ecosystem unavailable, use `wstd`; WASI 0.3 async new (2026-06) | Whole Rust ecosystem |
| Trials | Preopen copy/home, host-level fixtures, nothing escapes | Per-Trial process, proxy for fixtures, escape risk |

## Recommendation and its conditions

Run executable Contributions as **WASM components on wasmtime, Rust-authored**, one WIT world per Extension point, precompiled at install, instantiated per call or per Trial from the pooling allocator, with epoch deadlines and memory limits, all I/O through host-provided capabilities (preopens, `send_request`, a secrets interface, LLM/tool calls as host functions).

This holds if:

1. The first-release Extension points (hooks, tools, verifiers/evaluators, Plan node types, triggers) have request/response contracts. If a Channel or Knowledge source needs a persistent socket or a native library, add the **subprocess runtime later as an escape hatch**: separate risk tier above normal Plugins, network denied or forced through a host proxy, `credentials.toml` and home directories in `unreadable`, never available in Trials unless it runs with the Trial's roots.
2. Target WASI 0.2 (`wasm32-wasip2`, `wstd`) now; move to 0.3 once `wasm32-wasip3` is Tier 2 on stable (tracked for Rust 1.100) so Plugin authors get native async.
3. The in-process trust in wasmtime is acceptable. If not, host the same components in a Seatbelt-confined `rushdino-plugin-host` process; the Plugin ABI does not change and the cost is ~5 µs per call.
4. Toolchain provisioning for the authoring flow (rustup target, `cargo component` or `wit-bindgen`, `wasm-tools`) is settled separately; it is the main cost of the Rust-only choice.
5. Hardened runtime is solved before shipping. `scripts/sign-and-notarize.sh` signs `rushdino-server` with `--options runtime`, and `macos/Resources/RushDino.entitlements` grants no runtime exceptions. The Hardened Runtime forbids writable-then-executable memory unless the binary holds `com.apple.security.cs.allow-jit` (MAP_JIT only) or `com.apple.security.cs.allow-unsigned-executable-memory`, which Apple warns "exposes your app to common vulnerabilities" [APPLE-JIT] [APPLE-UEM]. Wasmtime does not allocate code memory with MAP_JIT, and signed hosts crash with "Code Signature Invalid" (wasmtime#11989, open since 2025-11-06) [WT-11989]. Before implementation, verify in a signed build whether loading precompiled components needs `allow-unsigned-executable-memory`. If it does, grant it to a separate `rushdino-plugin-host` binary rather than the server (see condition 3).

## Sources

- [BA-2022] Bytecode Alliance, "Wasmtime 1.0: A Look at Performance", 2022-09-06. https://bytecodealliance.org/articles/wasmtime-10-performance
- [BA-2023] Bytecode Alliance, "Wasmtime and Cranelift in 2023", 2023-11-21. https://bytecodealliance.org/articles/wasmtime-and-cranelift-in-2023
- [CABI] Component Model Canonical ABI. https://github.com/WebAssembly/component-model/blob/main/design/mvp/CanonicalABI.md
- [WT-SEC] Wasmtime security. https://docs.wasmtime.dev/security.html
- [WT-CFG] `wasmtime::Config` 49.0.1 (epoch vs fuel, pooling). https://docs.rs/wasmtime/latest/wasmtime/struct.Config.html
- [WT-COMP] `wasmtime::component::Component` (serialize, deserialize_file, component_type). https://docs.rs/wasmtime/latest/wasmtime/component/struct.Component.html
- [WASI-CTX] `wasmtime_wasi::WasiCtxBuilder` 49.0.1. https://docs.rs/wasmtime-wasi/latest/wasmtime_wasi/struct.WasiCtxBuilder.html
- [WT-HTTP] `wasmtime_wasi_http::WasiHttpHooks::send_request` 49.0.1. https://docs.rs/wasmtime-wasi-http/latest/wasmtime_wasi_http/trait.WasiHttpHooks.html
- [WASI-ROADMAP] WASI roadmap. https://wasi.dev/roadmap
- [RUST-BLOG] Rust blog, "The wasm32-wasip2 Target Has Reached Tier 2 Support", 2024-11-26. https://blog.rust-lang.org/2024/11/26/wasip2-tier-2/
- [RUST-P2] rustc book, `wasm32-wasip2`. https://doc.rust-lang.org/nightly/rustc/platform-support/wasm32-wasip2.html
- [RUST-P3] rustc book, `wasm32-wasip3`. https://doc.rust-lang.org/rustc/platform-support/wasm32-wasip3.html
- [RUST-P3-T2] rust-lang/rust#162588, release-notes tracking for Tier 2 `wasm32-wasip3`, milestone 1.100.0. https://github.com/rust-lang/rust/issues/162588
- [TOKIO] tokio 1.53.1 docs, "WASM support". https://docs.rs/tokio/latest/tokio/
- [WSTD] `wstd` 0.6.8. https://docs.rs/wstd/latest/wstd/
- [CM-LANG] Component Model book, language support. https://component-model.bytecodealliance.org/language-support.html
- [CHROMIUM] Chromium, Mac sandbox. https://chromium.googlesource.com/chromium/src/+/HEAD/sandbox/mac/README.md
- [APPLE-JIT] Apple, `com.apple.security.cs.allow-jit`. https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.allow-jit
- [APPLE-UEM] Apple, `com.apple.security.cs.allow-unsigned-executable-memory`. https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.allow-unsigned-executable-memory
- [WT-11989] bytecodealliance/wasmtime#11989, "Support mmap flag MAP_JIT for MACOS". https://github.com/bytecodealliance/wasmtime/issues/11989
- [LOCAL] Measured 2026-09-27 on Apple M1 Pro, 16 GB, macOS 26.5.2 (25F84), Python 3 `subprocess` harness. Profile identical to `seatbelt.rs` with `writable = [/tmp/pr211]`, `unreadable = [~/.rushdino]`. Spawn: 200 runs each of `/usr/bin/true` plain and under `sandbox-exec -p <profile>`. Round trip: 20 000 writes of a 60-byte JSON-RPC line to a long-lived `cat -u` (plain and confined), timing until the echoed line is read. Denial checks: `ls ~/.rushdino` and `curl https://example.com` under the profile. SBPL host syntax: `sandbox-exec -p '(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote ip "<host>:443"))' /usr/bin/true` with a hostname and with an IP (both exit 65). `man sandbox-exec` read on the same machine.
