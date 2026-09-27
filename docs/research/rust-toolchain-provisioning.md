# Rust toolchain provisioning on the operator's Mac

Research for [#212](https://github.com/kienhaminh/rush_dino/issues/212), part of the Plugins map [#208](https://github.com/kienhaminh/rush_dino/issues/208).

**Question:** how does RushDino get a Rust toolchain for building Plugins on a Mac that may have no `rustup` or `cargo`? Should it detect an existing install, or install and manage a private one under `~/.rushdino`? The answer covers both `wasm32-wasip2` and `aarch64-apple-darwin`.

Each finding is marked **[measured]** (run locally on 2026-09-27) or **[sourced]** (primary documentation, linked).

## Measurement setup

- Apple M1 Pro, 8 cores, 16 GB, macOS 26.5.2, full Xcode installed.
- Private toolchain in `/tmp/rtp` with `RUSTUP_HOME`, `CARGO_HOME`, `RUSTUP_TOOLCHAIN=stable` and `RUSTUP_AUTO_INSTALL=0` set. It was installed by `rustup-init -y --no-modify-path --profile minimal`, using rustup 1.29.1 and stable 1.98.1 (2026-09-03). The operator's global `~/.rustup` and `~/.cargo` were not touched.
- The machine was heavily loaded by other builds, with a 1-minute load average of 38–48 on 8 cores. All wall-clock times below are upper bounds. An idle machine will be faster.
- A first run went through the repo's `.cargo/config.toml` (`rustc-wrapper = "sccache"`), because cargo looks up config from the working directory. Those numbers were discarded. Every build time below was verified to have no `sccache` in `cargo -v` output.
- Test crates:
  - `p0`: hello world with no dependencies.
  - `p1`: a bin that uses `serde` (derive) and `serde_json`. This is a typical small tool.
  - `p2`: a `cdylib` component built with `wit-bindgen 0.46`, `serde` and `serde_json`, exporting `run: func(string) -> result<string,string>`. This is the likely shape of a wasm Plugin. It pulls 48 packages.

## Findings

### 1. Detecting an existing install versus a private one

- **[sourced]** Where rustup installs is set entirely by `RUSTUP_HOME` and `CARGO_HOME` at `rustup-init` time. The environment variables must then be set, and `CARGO_HOME/bin` must be on `PATH`, every time the toolchain is used ([rustup installation](https://rust-lang.github.io/rustup/installation/index.html)).
  - `--no-modify-path` keeps the operator's shell rc files untouched.
  - `RUSTUP_TOOLCHAIN` overrides the toolchain for every invocation, and that toolchain must already be installed.
  - `RUSTUP_AUTO_INSTALL=0` stops rustup from silently downloading a missing toolchain, for example one pinned by a stray `rust-toolchain.toml`.
  - `RUSTUP_DIST_SERVER` can point at a mirror ([rustup env vars](https://rust-lang.github.io/rustup/environment-variables.html)).
- **[measured]** A private install worked fully isolated: `rustup-init` → `rustup target add wasm32-wasip2` → builds. Nothing was written to `~/.rustup` or `~/.cargo`.
- **[measured]** The operator's existing toolchain on this machine has only `aarch64-apple-darwin` installed and no `wasm32-wasip2` target. Reusing an existing install therefore means mutating the operator's global toolchain (`rustup target add`) or failing.
  - Homebrew's `rust` formula has no rustup, so targets cannot be added to it at all.
  - The operator's `stable` channel also moves under RushDino whenever they run `rustup update`.
- **[repo]** GUI apps launched from Finder get a minimal `PATH`. `scripts/xcode-bundle-server.sh` already works around this (`export PATH="$HOME/.cargo/bin:..."`). Detection would have to probe `~/.cargo/bin` and Homebrew paths explicitly.
- **[repo]** `scripts/install.sh` currently runs the upstream `sh.rustup.rs` installer into the global `~/.cargo` when `cargo` is missing. That script is for building RushDino itself, not for Plugins.

### 2. Targets and the native linker (important)

- **[sourced]** `wasm32-wasip2` is Tier 2.
  - It outputs a WebAssembly **component**, not a core module.
  - It needs a runtime with WASI preview 2 and component support. "Wasmtime 17 and above is able to run this target natively" ([wasm32-wasip2](https://doc.rust-lang.org/rustc/platform-support/wasm32-wasip2.html)).
  - It uses a self-contained sysroot, so "no external compiler is required". wasi-sdk is needed only for `staticlib` output, an external linker, or building std from source ([wasm32-wasip1](https://doc.rust-lang.org/rustc/platform-support/wasm32-wasip1.html)).
- **[measured]** The toolchain ships `rust-lld` and `wasm-component-ld` in `lib/rustlib/aarch64-apple-darwin/bin/`. The `.wasm` outputs start with `00 61 73 6d 0d 00 01 00`, which is the component-layer header.
- **[sourced]** `aarch64-apple-darwin` is Tier 1 and needs macOS 11+. Linking needs the macOS SDK, found via `xcrun --sdk macosx --show-sdk-path` or `SDKROOT` ([apple-darwin](https://doc.rust-lang.org/rustc/platform-support/apple-darwin.html)). In practice that means the Xcode Command Line Tools (CLT).
- **[measured, simulated]** A missing CLT was simulated by setting the host linker to `/usr/bin/false` (`CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER`):

  | Build | Result |
  | --- | --- |
  | `p0` → wasm32-wasip2 (no deps) | ok |
  | `p1` → wasm32-wasip2 (serde derive) | **fails**: build scripts and proc-macros are linked for the host |
  | `p0` → aarch64-apple-darwin | **fails** |

  **The CLT are therefore required for both targets** as soon as a Plugin uses a derive macro, `wit-bindgen`, or any crate with a `build.rs`, which is nearly always. Provisioning must check `xcode-select -p` and send the operator to `xcode-select --install`. That step needs a GUI prompt and cannot be done silently. The CLT download size was not measured.

### 3. Download size and disk footprint

Component tarballs for stable 1.98.1 were measured from `static.rust-lang.org` with HTTP `Content-Length` **[measured]**:

| Component | Download (.tar.xz) |
| --- | --- |
| `rustup-init` (aarch64-apple-darwin) | 11.3 MB |
| `rustc` | 49.0 MB |
| `cargo` | 8.9 MB |
| `rust-std` aarch64-apple-darwin | 29.8 MB |
| **Minimal profile, native only** | **≈ 99 MB** |
| `rust-std` wasm32-wasip2 | +24.5 MB |
| **Minimal + wasm32-wasip2** | **≈ 124 MB** |
| (default profile would add clippy 2.9, rustfmt 1.5, rust-docs 24.1) | (+28.5 MB) |

- **[sourced]** The `minimal` profile is `rustc`, `rust-std` and `cargo`. `default` adds `rust-docs`, `rustfmt` and `clippy` ([profiles](https://rust-lang.github.io/rustup/concepts/profiles.html)). The channel manifest also lists `rust-mingw` under minimal, but it is Windows-only and not installed on macOS.
- **[measured]** Disk use after install:
  - `RUSTUP_HOME` is 447 MB. The largest parts are `lib/` at 387 MB, of which the host `rust-std` is 152 MB, and `bin/` at 42 MB.
  - `CARGO_HOME` is 11 MB, the rustup proxies.
  - Adding `wasm32-wasip2` adds 103 MB, for a **total of about 560 MB**.
  - The install took 35 s for the native toolchain and 7 s for the target, on a home connection.
- **[measured]** Per-Plugin build output:

  | Build | Target dir | Artifact |
  | --- | --- | --- |
  | `p1` native, release + debug | 86 MB | 534 KB binary |
  | `p1` wasm release | 36 MB | 194 KB `.wasm` |
  | `p2` wasm release | 184–210 MB | 179 KB `.wasm` |

  Target dirs need pruning or a shared-dir policy. Only the final artifact is worth keeping.

### 4. Build times (upper bounds, load ≈ 40 on 8 cores) **[measured]**

| Crate / target | Clean (first) build | Touch `src` and rebuild |
| --- | --- | --- |
| `p1` native release | 28.2 s | 2.2 s |
| `p1` native debug | 20.3 s | 0.7 s |
| `p1` wasm32-wasip2 release | 18.7 s | 2.7 s |
| `p2` (wit-bindgen) wasm32-wasip2 release | 61.7 s | 2.3 s |

- Dependencies dominate clean builds, mostly `syn`, `serde_derive` and `serde_core`. Incremental rebuilds of the Plugin's own crate take a few seconds.
- Building `p1` into `p2`'s target dir took 26.5 s. It did **not** reuse `p2`'s compiled `serde`, because a different set of features was enabled.
- A shared target dir across Plugins helps only when dependency versions and features line up. A per-Plugin target dir is simpler and costs disk (see §3).
- Earlier runs through sccache showed wall times of 7–14 s. sccache on the operator's machine is not something to count on.

### 5. Offline behaviour **[measured + sourced]**

- Installing the toolchain and adding a target need the network. `RUSTUP_DIST_SERVER` can point at a local mirror.
- **[sourced]** `--offline`, `net.offline` or `CARGO_NET_OFFLINE` makes cargo "avoid accessing the network, and attempt to proceed with locally cached data" ([cargo config](https://doc.rust-lang.org/cargo/reference/config.html)).
- **[measured]** An offline build succeeds only if **every crate version the resolver picks is already in `CARGO_HOME/registry`**.
  - Adding `regex` offline with an empty cache failed with `no matching package named 'regex' found … offline mode`.
  - Adding `anyhow` offline succeeded, but only because `p2`'s `wit-bindgen` graph had already cached it.
- With the toolchain and crates cached, all builds above ran with `--offline`.

### 6. Crate fetching and caching **[sourced + measured]**

- **[sourced]** `CARGO_HOME/registry/{index,cache,src}` holds the sparse index, the `.crate` archives and the extracted sources. `git/{db,checkouts}` holds git dependencies ([cargo home](https://doc.rust-lang.org/cargo/guide/cargo-home.html)).
- **[measured]** Fetching `p1`'s graph took about 5 s and 9.3 MB. After `p2` as well, the registry was 34 MB: index 3.8 MB, `.crate` files 3.3 MB, extracted sources 27 MB.
- **[sourced]** Cargo automatically deletes global-cache files unused for **3 months**, if they came from the network, and **1 month**, if they can be regenerated. It checks at most daily (`cache.auto-clean-frequency`). **This cleanup is disabled when cargo runs offline** ([cargo config, `[cache]`](https://doc.rust-lang.org/cargo/reference/config.html)). The consequences:
  - With a private `CARGO_HOME` used online, Plugins that are rarely rebuilt can lose their cached crates and then fail offline.
  - Always offline, the cache only grows.
- **[sourced]** Vendoring:
  - `cargo vendor` copies a Plugin's dependencies into the Plugin.
  - `[source.crates-io] replace-with = "vendored-sources"` plus `directory = "vendor"` in the Plugin's `.cargo/config.toml` makes builds fully offline and reproducible ([cargo config, source replacement](https://doc.rust-lang.org/cargo/reference/config.html)).
  - Vendored sources can also be fully inspected, which fits the inspect/audit step in #208.
- Committing `Cargo.lock` with the Plugin and building with `--locked` pins the exact graph that was inspected. Building with `--offline --locked` after one approved fetch gives reproducible rebuilds without the network.

### 7. Notarization and code signing

- **[sourced]** Notarization requires everything the app distributes to be:
  - signed with Developer ID,
  - run under the hardened runtime,
  - signed with a secure timestamp.
  ([Notarizing macOS software](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)). Bundling a toolchain inside `RushDino.app` would mean re-signing roughly 560 MB of rustc, cargo, lld and dylibs with RushDino's identity and notarizing them. Downloading the toolchain after install avoids that. `scripts/sign-and-notarize.sh` signs only `rushdino-server` and the app binary.
- **[measured]** Binaries installed by rustup, and binaries cargo builds, are **ad-hoc, linker-signed** (`flags=0x20002(adhoc,linker-signed)`). That meets the Apple Silicon requirement that code be signed. They carry `com.apple.provenance` but **no `com.apple.quarantine`**, so Gatekeeper's quarantine check does not apply, and they ran without prompts.
  - Apple documents that an app's downloads are quarantined by default only when it sets `LSFileQuarantineEnabled` ([docs](https://developer.apple.com/documentation/bundleresources/information-property-list/lsfilequarantineenabled)).
  - If RushDino downloads `rustup-init` itself with `URLSession`, it should not set that key, or it must strip the xattr.
  - The repo's app is not sandboxed (`macos/Resources/RushDino.entitlements`: `app-sandbox = false`), so writing and executing under `~/.rushdino` is allowed.
- **[sourced]** Library validation under the hardened runtime prevents "loading frameworks, plug-ins, or libraries unless they're either signed by Apple or signed with the same Team ID as the main executable." Turning it off needs `com.apple.security.cs.disable-library-validation`, and Gatekeeper runs extra checks on apps that have it ([entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.disable-library-validation)). Plug-ins inherit the host's entitlements ([Hardened Runtime](https://developer.apple.com/documentation/security/hardened-runtime)). So:
  - **Native Plugins must not be `dlopen`ed into the hardened `rushdino-server`.** Running them as child processes avoids library validation, which applies to code loaded in-process.
  - Wasm Plugins avoid the issue because they are data run by an embedded runtime. If that runtime JIT-compiles inside the hardened server, it needs the hardened-runtime JIT capability, since "the Hardened Runtime … disallow[s] … just-in-time (JIT) compilation" unless an entitlement is added. This belongs to the Plugin runtime ticket.

### 8. Licensing **[sourced]**

- rustc, std and cargo are dual-licensed MIT / Apache-2.0 ([Rust licenses](https://www.rust-lang.org/policies/licenses)). rustup is MIT / Apache-2.0 as well.
- Downloading the official toolchain onto the operator's machine through rustup means RushDino redistributes nothing, so no license obligations arise.
- Bundling it would mean shipping the license texts, including LLVM's Apache-2.0 with LLVM exception, which is shipped inside rustc.
- The trademark policy allows stating that software is compatible with Rust, but not implying endorsement ([trademark policy](https://rustfoundation.org/policy/rust-trademark-policy/)). A UI string such as "Install Rust toolchain" is fine.

## Recommendation

1. **Private, RushDino-managed toolchain; never mutate or depend on the operator's.**
   - Download the official `rustup-init` (checking it against its `.sha256`).
   - Install into `~/.rushdino/toolchain/{rustup,cargo}` with `-y --no-modify-path --profile minimal`.
   - Pin a specific version (e.g. `1.98.1`), not `stable`, so Plugin builds are reproducible and RushDino controls upgrades.
   - Add `wasm32-wasip2`.
   - Invoke cargo with `RUSTUP_HOME`, `CARGO_HOME`, `RUSTUP_TOOLCHAIN=<pinned>` and `RUSTUP_AUTO_INSTALL=0` set explicitly, with no reliance on `PATH`.
   - Cost: about 124 MB download and 560 MB on disk, once, behind operator consent in the macOS app.
   - An existing operator toolchain can be offered as an explicit opt-in. It should not be the default, because it usually lacks `wasm32-wasip2` and moves with `rustup update`.
2. **Check the Xcode CLT up front.** They are needed for both targets in practice (§2). Detect with `xcode-select -p`, and if missing, trigger `xcode-select --install` and wait. This is a prerequisite that RushDino cannot install silently.
3. **Treat `wasm32-wasip2` as the default Plugin target.** Its output is a small sandboxable component and needs no code-signing at load time. Native `aarch64-apple-darwin` Plugins are only an escape hatch, run as child processes and never loaded in-process.
4. **Make Plugin dependencies explicit and offline-capable.**
   - Each Plugin ships a `Cargo.lock`.
   - The authoring step does one network fetch, preferably `cargo vendor` into the Plugin so the inspect step sees every source line.
   - All later builds use `--offline --locked`.
   - A private `CARGO_HOME` for fetching is fine. Its automatic 1–3-month cleanup does not matter once dependencies are vendored.
5. **Expect a first build of about 20–60 s and rebuilds of about 1–3 s.** These are upper bounds from a loaded machine. Keep per-Plugin target dirs outside the Plugin package and prune them after a successful build. Only the `.wasm` artifact (about 200 KB) is needed at runtime.
6. **Do not bundle the toolchain in the notarized `.app`**, and don't set `LSFileQuarantineEnabled`.

## Open for other tickets

- Which wasm runtime `rushdino-server` embeds (Wasmtime or another) and its JIT entitlement under the hardened runtime.
- Upgrade policy for the pinned toolchain version, and garbage collection of old toolchains and target dirs.
- CLT download size and first-run UX; not measured here.
