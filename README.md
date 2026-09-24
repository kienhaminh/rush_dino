# RushDino

<p align="center">
  <img src="./logo.png" alt="RushDino logo" width="320" />
</p>

RushDino is an **open-source local AI assistant platform** written in Rust, designed to run powerful agents on your own machine with fast, privacy‑preserving workflows. It focuses on being **developer-friendly, extensible, and easy to integrate** into your existing tools and automation.

## Product Docs

- [Vision](./VISION.md)
- [Security](./SECURITY.md)
- [Architecture](./ARCHITECTURE.md)
- [Detailed system architecture](./docs/system-architecture.md)
- [Installation & Deployment](./docs/deployment-guide.md)

## Quickstart (pre-built binary)

**Linux x86_64 (glibc 2.39+, e.g. Ubuntu 24.04+):**

```bash
# One-liner installer
curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | bash

# Or download manually — see docs/deployment-guide.md (Option A1) for step-by-step instructions
```

After installing, run `rushdino init` then `rushdino start`.

## Quickstart (from source)

1. Install Rust stable
2. Build the backend:
   - `./scripts/install.sh`
3. Initialize config:
   - `rushdino init`
4. Start server in foreground:
   - `rushdino start`

On macOS, build and run the native SwiftUI app (`macos/`) with
`./script/build_and_run.sh`. The standalone server exposes APIs on port
`28847`; it no longer serves a browser UI.

## Release

- Build a stable release: `./scripts/release.sh patch --latest`
- Build a beta release: `./scripts/release.sh patch --beta`
- Full release guidelines: [docs/deployment-guide.md](./docs/deployment-guide.md)

## Upgrade and Downgrade

- Upgrade to latest stable: `rushdino upgrade`
- Upgrade to latest beta: `rushdino upgrade --beta`
- Upgrade to a pinned release: `rushdino upgrade --version 1.2.3`
- Downgrade to a pinned release: `rushdino downgrade --version 1.2.3`

## CLI

- `rushdino init`
- `rushdino start`
- `rushdino stop`
- `rushdino restart`
- `rushdino status`
- `rushdino upgrade`
- `rushdino downgrade --version <version>`

## License

MIT
