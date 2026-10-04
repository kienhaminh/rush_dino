# `bash` writes only inside a Seatbelt fence

Status: accepted

## Context

ADR 0017 judges a shell command by its text, so a command that hides what it does (a script written and then run, a name built from variables) can pass. Whatever the text says, the operating system can bound what the process does. `bash` ran `sh -c` with the server's own rights in the server's working directory: it could write anywhere the user can, including the runtime's credentials and database.

## Decision

- **Writes are fenced.** On macOS, the server's `execute_shell` runs each command under `sandbox-exec` with `(allow default)` and every file write denied except: the agent's workspace (`workspace_override`, else the runtime home, as for the file tools), the folders linked to the Project the agent works for, the temp directories, and package caches under the user's home (`~/.cargo/registry`, `~/.cargo/git`, `~/.npm`, `~/.cache`, `~/Library/Caches`, SwiftPM). Reads and the network stay open, so `git`, `cargo`, `npm`, `curl` and local servers keep working.
- **A Project's folders are writable for its agents.** Specialists run in a private workspace, so a build in the user's code needs the folders the user linked to the Project. A linked folder counts only if it is a project directory by the rule `coding_agent` uses (not `/`, not the home or one of its ancestors, not inside the runtime home) and is not a hidden directory or `Library` under the home, where keys and start-up files live. The Project's managed folder is not included, so a shell cannot rewrite approved Specs. Main outside a Project and any agent outside a Project scope have none.
- **Runtime state is closed.** The runtime home's `credentials.toml`, `data.db` (with its journal files) and `.supervisor` can be neither read nor written, by any name the command builds.
- **The command starts in the workspace.** With no `cwd` it runs there, not in the server's working directory; a relative `cwd` is relative to the workspace; an absolute one outside the workspace and the Project's folders can be read but not written.
- **A refused write says so.** When a failed command's stderr shows the sandbox refused it, the result ends with a note that `bash` is fenced, where it can write, and that SwiftPM-style tools that start their own sandbox need `--disable-sandbox`.
- **Where Seatbelt cannot be applied** (not macOS, or the server already runs inside a sandbox), commands run unfenced, as before; the server logs it once.
- **The fence sits under ADR 0017.** Jev and the detector still judge the command first; the fence bounds what one they miss can do.
- **Not covered.** `coding_agent` starts Claude Code, whose `Bash` calls run outside this fence; ADR 0017 judges them. Nothing stops a command from reading secrets outside the runtime home, from sending data over the network, or from deleting inside the workspace.

## Consequences

- `bash` cannot write outside its workspace and its Project's folders: Main outside a Project is bound to the runtime home. Writing elsewhere needs a tool with its own grant, such as `coding_agent`.
- A tool that starts its own Seatbelt profile fails inside the fence ("sandbox_apply: Operation not permitted").
- A new package manager with a cache outside the list fails on its first write until the list names it.
