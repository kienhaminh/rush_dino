# Jev judges each shell command; the user is asked only when it cannot

Status: accepted

## Context

ADR 0016 removed every approval so the team could coordinate without waiting for a person. That leaves nothing between an agent and `rm -rf` or a download piped into a shell. A rule list alone cannot tell `rm -rf build` in the workspace from `rm -rf ~`, and cannot see a command that hides what it does (a script written and then run). Asking the user each time is a setting nobody wants to manage. Jev (the TypeSafe judgment model, already used for ranking and memory) can read the command and its workspace and decide.

## Decision

- **Jev decides.** With a TypeSafe key, every command of the `bash` tool and every `Bash` call of a coding agent goes to Jev as one Noul question: could it, run in the agent's workspace, lose hard-to-recover data, expose secrets, run hidden or downloaded code, or change the machine outside the workspace. A score of 0.5 or more blocks the command with an error the model reads ("Blocked: ... use a safer way or tell the user what you need"); a lower score runs it. Nobody is asked.
- **The detector is a hint and a fallback.** `rushdino_security::shell_danger::dangerous` reads the command's words, past quoting, chaining, wrappers (`sudo`, `env`, `nohup`, `xargs`, `sh -c`) and flag clusters, and returns why it looks dangerous, or nothing. Its reason goes to Jev as context and does not decide while Jev answers.
- **When Jev cannot answer** (no key, an error, no answer within two seconds), the detector decides: a flagged command becomes a card in Main's chat naming the agent, the command and why, with Allow or Deny (a typed answer fails the command with that text), and any other command runs. A delegate's card goes to the chat of the run it works for; a run with no chat to ask in, such as a cron job, fails the flagged command and says so.
- **What leaves the machine.** The command, cut to 4000 bytes with known credentials and secret-shaped text redacted, and the workspace path.
- **Every agent, the same rule.** Main, Project PMs and teammates are treated alike; there are no levels, patterns or settings. `coding_agent` always starts Claude Code with `--permission-mode acceptEdits` and a permission prompt, so each `Bash` call goes through the same check and its other tools run.
- **Not covered.** File tools are already confined to the workspace. `exec.process` of a command task runs in its own confined domain and is not checked. `bash` also runs inside a write fence (ADR 0018), which bounds a command this judgment misses.

## Amends ADR 0016

"Tool calls, shell commands and coding-agent runs go ahead without asking" holds except for a command Jev blocks, or one the detector flags while Jev cannot answer. The rest of ADR 0016 is unchanged: the user is asked only through cards in the chat, never for a secret.

## Consequences

- No state is stored and no setting exists; the rule changes with the Jev question, the 0.5 threshold and the detector.
- Jev's verdict is final while it answers: a command it rates safe runs even if the detector flagged it, and a dangerous command it rates safe runs.
- Every shell command waits up to two seconds for Jev when a TypeSafe key is set.
- A background or cron run that Jev cannot judge and the detector flags cannot ask, so the command fails.
- The coding agent's `coding_agents.permission_mode` setting does not exist.
