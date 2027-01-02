---
title: "Safety & Guardrails"
description: "How RushDino protects your host with the 3-Zone Machine-Wide Sandbox, local egress proxy, git checkpoints, and operator approvals."
---

Because RushDino bots can read files, run commands, and use tools on your host, the runtime enforces a **3-Zone Machine-Wide Sandbox** across file tools, OS-contained shells, and outbound network requests.

## 3-Zone Filesystem Sandbox

Every path is canonicalized (resolving symlinks and parent paths for targets that do not yet exist) before zone evaluation, and sensitive environment variables (`RUSH_DINO_*`, `*_API_KEY`, `*_TOKEN`, `*_SECRET`, `AWS_*`, etc.) are scrubbed from bot shells.

### Zone 0 — Protected (3 Layers)

Zone 0 protects credentials, RushDino's own state, and system persistence. Precedence runs from **Layer 1** (highest, immutable) to **Layer 3** operator overrides, then **Layer 2** smart defaults:

1. **Layer 1 — Core Hard-Deny (immutable, never overridable):**
   - **No read or write:** `~/.rushdino/credentials.toml`, `~/.rushdino/sessions.db*`, `~/.rushdino/data.db*`, and OS Keychains (`~/Library/Keychains`, `/Library/Keychains`, `~/.local/share/keyrings`).
   - **No write (read/exec allowed):** `~/.rushdino/config.toml`, `~/.rushdino/plugins`, shell startup files (`~/.zshrc`, `~/.zshenv`, `~/.zprofile`, `~/.zlogin`, `~/.bashrc`, `~/.bash_profile`, `~/.profile`, `~/.config/fish/config.fish`), OS persistence locations (`~/Library/LaunchAgents`, `/Library/LaunchAgents`, `/Library/LaunchDaemons`, `~/.config/systemd/user`, `~/.config/autostart`, `/etc/cron*`), and system directories (`/System`, `/usr`, `/bin`, `/sbin`, `/etc`, `/private/etc`, `/Library`, `/Applications`, `/var` except temporary folders).
2. **Layer 2 — Env-Aware Smart Defaults & Presets (overridable by Layer 3):**
   - **Environment discovery:** Before scrubbing child environments, RushDino inspects host variables (`KUBECONFIG`, `AWS_SHARED_CREDENTIALS_FILE`, `AWS_CONFIG_FILE`, `DOCKER_CONFIG`, `GNUPGHOME`, `NPM_CONFIG_USERCONFIG`, `CARGO_HOME`) and protects the credential paths they point to.
   - **Default presets** (`ssh`, `cloud`, `package_tokens`, `browsers`, `dotenv`):
     - `ssh`: `~/.ssh`
     - `cloud`: `~/.aws`, `~/.kube`, `~/.config/gcloud`, `~/.azure`, `~/.docker/config.json`, `~/.config/gh/hosts.yml`
     - `package_tokens`: `~/.netrc`, `~/.git-credentials`, `~/.npmrc`, `~/.pypirc`, `~/.cargo/credentials`, `~/.cargo/credentials.toml`, `~/.1password`, `~/.password-store`
     - `browsers`: Chrome, Arc, Brave, Safari, Firefox, and Edge profiles plus macOS `~/Library/Cookies`
     - `dotenv`: `.env` and `.env.*` files (excluding `.env.example`, `.env.sample`, and `.env.template`)
   - **Secret key filenames:** `id_rsa`, `id_ed25519`, `*.pem`, `*.p12`, and `*.pfx`.
3. **Layer 3 — Operator `[sandbox]` config in `config.toml`:**
   Customize presets, extra denials, read exceptions, and allowed hosts in `~/.rushdino/config.toml`:

   ```toml
   [sandbox]
   presets = ["ssh", "cloud", "package_tokens", "browsers", "dotenv"]
   deny_read = ["~/Documents/Taxes"]
   deny_write = ["~/Documents/Archive"]
   allow_read = ["~/code/myapp/.env"]   # Overrides Layer 2 only; never overrides Layer 1
   allow_hosts = ["api.internal.example"]
   ```

### Zone 1 — Allowed Without Prompting

- **Read:** Machine-wide read access except paths denied in Zone 0.
- **Write:**
  - The turn's working directory and temporary directories (`/tmp`, `/var/tmp`, `$TMPDIR`).
  - Standard developer package and build caches (`~/.cargo/registry`, `~/.cargo/git`, `~/.cargo/.package-cache`, `~/.npm`, `~/.pnpm-store`, `~/.yarn`, `~/.bun/install/cache`, `~/go/pkg/mod`, `~/.cache/{pip,uv,go-build,yarn,ms-playwright}`).
  - Persistent folder grants you approved for that bot.
  - **Implicit Turn Grants:** When you explicitly name a path in a direct chat message, that bot automatically receives write access for that turn—expanding to the **git repository root** when the path is inside a git repo, or to the folder (or parent directory of a file) otherwise. Blanket grants to `/` or `$HOME` are never created, grants expire when the turn ends, and paths from tool outputs, web fetches, routines, background tasks, or peer messages never create turn grants.

### Zone 2 — Ask to Write

Any write target outside Zone 0 and Zone 1 is blocked and queued as a pending approval request for you to decide in **Settings → Sandbox**. Bots have no self-grant tool.

## Network Egress Proxy (Net Zones 0, 1, 2)

Bot shells route outbound HTTP/HTTPS traffic through RushDino's local `EgressProxy`, while the OS sandbox blocks raw outbound TCP except to `127.0.0.1:<proxy_port>`:

- **Net Zone 0 (Blocked):** Private, loopback, link-local, and cloud metadata IP addresses are blocked after DNS resolution to prevent SSRF and host-network pivoting.
- **Net Zone 1 (Allowed):** Standard development/package hosts, `[sandbox].allow_hosts`, persistent host grants for that bot, and public hostnames named in your direct chat message for that turn.
- **Net Zone 2 (Ask to Connect):** Unfamiliar public hosts receive HTTP `403` and queue a pending approval request.

## Approvals, Grants, and Undo in Settings → Sandbox

Open **Settings → Sandbox** in RushDino Desktop to review approvals, manage grants, and roll back repository edits:

- **Waiting for Approval:** Appears whenever a bot is waiting on a Zone 2 folder or host request. Choose **Allow Once** (one-turn grant), **Allow Always** (persists as a bot grant), or **Deny**.
- **Runs (Git Checkpoints):** Before a bot's run first modifies a git repository, RushDino records a non-destructive snapshot of tracked files and pre-existing untracked files without mutating your working tree or index. Click **Undo Run** to put tracked files back and remove newly added untracked files while keeping any commits intact.
- **Allowed Beyond the Turn:** Lists every persistent folder and host granted to each bot. Click **Remove** to revoke a grant so the bot asks again next time.

## OS Containment

- **macOS:** Bot shells run inside a macOS Seatbelt (`sandbox-exec`) profile. Layer 1 core write-denies are emitted last so they always override broader allow rules, and outbound TCP is restricted to the local `EgressProxy`.
- **Linux:** Bot shells use Landlock LSM where supported by the kernel (falling back safely when unavailable) together with environment scrubbing and the local `EgressProxy`.
- **Windows:** Bot shells run inside Job Object process-group containment with environment scrubbing and the local `EgressProxy`.
- **Coding agent CLIs:** Bots running on Claude Code, Codex, OpenCode, or Antigravity have the CLI's own shell, file, and web tools disabled so their work passes through RushDino's sandbox, egress proxy, git checkpoints, and **Undo Run**. MCP servers you added to OpenCode or Antigravity yourself remain available.

## Outgoing Safety Checks & Scoped Access

- **Checking what goes to other people:** Before a bot posts into a shared Telegram chat or runs a mutating connector action (sending email, creating an invite or document), RushDino verifies that links, email addresses, UUIDs, and long numbers appeared in your messages, the bot's instructions, or tool results. Any unseen item pauses the step once so the bot can verify it. Connector actions containing password, token, or API key fields are always refused.
- **Per-bot tool permissions:** Each bot only receives the tools and granular `<resource>:<action>` permissions granted to it.
- **Operator-only server access:** Connecting Desktop to a server requires signed device authentication via one-time `connect-code` pairing, and Telegram requires one-time `/pair <CODE>` DM binding.
