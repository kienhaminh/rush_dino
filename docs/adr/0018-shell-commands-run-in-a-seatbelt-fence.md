# Shell commands write only inside a Seatbelt fence

Status: accepted

## Context

ADR 0017 judges a shell command by its text, so a command that hides what it does (a script written and then run, a name built from variables) can pass. Whatever the text says, the operating system can bound what the process does. `bash` ran `sh -c` with the server's own rights in the server's working directory: it could write anywhere the user can, including the runtime's credentials and database.

## Decision

- **Writes are fenced.** On macOS, the server's `execute_shell` runs each command under `sandbox-exec` with `(allow default)` and every file write denied except: the agent's workspace (`workspace_override`, else the runtime home, as for the file tools), the folders linked to the Project the agent works for, the temp directories, and package caches under the user's home (`~/.cargo/registry`, `~/.cargo/git`, `~/.npm`, `~/.cache`, `~/Library/Caches`, SwiftPM). Reads and the network stay open, so `git`, `cargo`, `npm`, `curl` and local servers keep working.
- **A Project's folders are writable for its agents.** Specialists run in a private workspace, so a build in the user's code needs the folders the user linked to the Project. A linked folder counts only if it is a project directory by the rule `coding_agent` uses (not `/`, not the home or one of its ancestors, not inside the runtime home) and is not a hidden directory or `Library` under the home, where keys and start-up files live. The Project's managed folder is not included, so a shell cannot rewrite approved Specs. Main outside a Project and any agent outside a Project scope have none.
- **Runtime state is closed.** The runtime home's `credentials.toml`, `data.db` (with its journal files) and `.supervisor` can be neither read nor written, by any name the command builds.
- **The command starts in the workspace.** With no `cwd` it runs there, not in the server's working directory; a relative `cwd` is relative to the workspace; an absolute one outside the workspace and the Project's folders can be read but not written.
- **A refused write says so.** When a failed command's stderr shows the sandbox refused it, the result ends with a note that `bash` is fenced, where it can write, and that SwiftPM-style tools that start their own sandbox need `--disable-sandbox`.
- **Where Seatbelt cannot be applied** (not macOS, `sandbox-exec` missing or blocked, or a parent sandbox that forbids it), the server finds out at start by applying a profile to `/usr/bin/true`. Every shell command that is not plainly read-only then waits for Allow or Deny in Main's chat, whatever Jev or the detector says (Jev is not asked, since the answer is to ask); a run with no chat fails the command. `/healthz` reports `shell_sandbox`, and Settings shows the fence as On or Off.
- **The coding agent runs in a fence too.** `coding_agent` starts Claude Code under `sandbox-exec` with writes confined to its project directory, the temp directories, the package caches and its own state (`~/.claude`, `~/.claude.json*`); the shell commands Claude Code runs inherit it, and its edits are bounded to the directory. Run by hand, Claude Code worked under this profile (a plain turn, a `Write` and `git commit` in the directory) and a `Bash` write to the home directory was refused. The repository test drives a fake `claude`, since a real one needs an account.
- **The fence sits under ADR 0017.** Jev and the detector still judge the command first; the fence bounds what one they miss can do.
- **Not covered.** Nothing stops a command from reading secrets outside the runtime home (`~/.ssh`), from sending data over the network, or from deleting inside the workspace or a linked folder; ADR 0017 judges those commands.

## Apple deprecates `sandbox-exec`

`man sandbox-exec` marks it DEPRECATED, but it still ships and Chromium, Claude Code and Codex rely on it. No Apple-supported replacement confines one child process: App Sandbox confines a whole signed app with static entitlements, and Containerization runs Linux, which cannot build the project's macOS and Swift code. We keep Seatbelt with the smallest profile (`allow default`, deny writes), which depends least on the macOS version, and treat its absence as the fallback above. `seatbelt.rs` (`Fence`, `run_fenced`, `fenced_command`) is the one place a backend would change.

## Consequences

- `bash` cannot write outside its workspace and its Project's folders: Main outside a Project is bound to the runtime home. Writing elsewhere needs a tool with its own grant, such as `coding_agent`.
- Where the fence is unavailable, including a headless server on Linux, each shell command that can write asks, and a cron or background run fails it.
- A tool that starts its own Seatbelt profile (SwiftPM building a manifest) fails inside the fence with "sandbox_apply: Operation not permitted" and needs `--disable-sandbox`. `bash` adds a note saying so; Claude Code gets no note, so the `coding_agent` description tells the model.
- A new package manager with a cache outside the list fails on its first write until the list names it.
