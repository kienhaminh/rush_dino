# A dangerous shell command waits for the user's OK, asked in Main's chat

Status: accepted

## Context

ADR 0016 removed every approval so the team could coordinate without waiting for a person. That leaves nothing between an agent and `rm -rf` or a download piped into a shell. Asking per agent, with levels the user tunes, is a setting nobody wants to manage. The user wants the system to notice a dangerous action by itself and the answer to come from one place: the chat with Main.

## Decision

- **The system decides what is dangerous.** `rushdino_security::shell_danger::dangerous` reads a shell command's words, past quoting, chaining (`;`, `&&`, `||`, `|`, newlines, `$( )`), wrappers (`sudo`, `env`, `nohup`, `xargs`, `sh -c`) and flag clusters, and returns why it needs an OK, or nothing. It flags recursive deletes, running as another user, recursive permission changes, writes to disks, discarded git work and force pushes, force-killing processes, changes to the machine (services, preferences, cron), downloads piped into a shell, uploads of local data and connections to other machines, secrets and shell startup files, the keychain and `osascript`. It is a best effort: a dangerous command it does not recognise runs.
- **Every agent, the same rule.** Main, Project PMs and teammates are treated alike; there are no levels, patterns or settings.
- **The question is a card in Main's chat.** It names the agent, shows the command and why it needs an OK, and offers Allow or Deny; a typed answer fails the command with that text. A delegate's card goes to the chat of the run it works for, not to its own conversation. A run with no chat to ask in, such as a cron job, fails the command and says so.
- **Where it applies.** The `bash` tool, and the `Bash` calls of a coding agent: `coding_agent` always starts Claude Code with `--permission-mode acceptEdits` and a permission prompt, and every `Bash` call goes through the same check, so the safe ones run unasked. Its other tools run.
- **Not covered.** File tools are already confined to the workspace. `exec.process` of a command task runs in its own confined domain and is not checked.

## Amends ADR 0016

"Tool calls, shell commands and coding-agent runs go ahead without asking" holds except for a command the detector flags. `bash` had no denylist; it now has a detector that asks instead of blocking. The rest of ADR 0016 is unchanged: the user is asked only through cards in the chat, never for a secret.

## Consequences

- No state is stored and no setting exists; the rule changes only with the detector.
- A background or cron run that needs a flagged command cannot ask, so the command fails.
- The coding agent's `coding_agents.permission_mode` setting does not exist.
