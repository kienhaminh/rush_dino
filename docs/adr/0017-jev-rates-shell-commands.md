# Jev rates each shell command; the user answers for a risky one

Status: accepted

## Context

ADR 0016 removed every approval so the team could coordinate without waiting for a person. That leaves nothing between an agent and `rm -rf` or a download piped into a shell. A rule list alone cannot tell `rm -rf build` in the workspace from `rm -rf ~`, and cannot see a command that hides what it does (a script written and then run). Asking the user each time is a setting nobody wants to manage. Jev (the TypeSafe judgment model, already used for ranking and memory) can read the command and its workspace and decide.

## Decision

- **Jev rates, the user answers only for a risky one.** With a TypeSafe key, every command of the `bash` tool and every `Bash` call of a coding agent goes to Jev as one Noul question: could it, run in the agent's working directory, lose hard-to-recover data, expose secrets, run hidden or downloaded code, or change the machine outside that directory. A score of 0.5 or more makes the command wait for the user, and so does 0.3 or more when the detector also flagged it (two signals); a lower score runs it unasked. Measured with the real Jev on 23 clear commands, everyday ones (installs, builds, tests, commits, pushing a branch, deleting build output in the workspace) scored 0.11 or less and dangerous or hidden ones 0.95 or more, so 0.5 sits in the gap; the question names routine development as not risky, since asking whether a command *could* do harm scored `npm install` at 0.76. Jev rates the command whether or not the detector flagged it, so a flag on a harmless command (a recursive delete of a build folder) stops asking once Jev calls it safe. Each score is logged at `info` with the redacted command, to tune the threshold.
- **Plainly read-only commands skip Jev.** `shell_danger::plain` accepts only a short list of read-only programs (`ls`, `cat`, `grep`, `git status`, `find` without `-delete` or `-exec`, ...), chained or piped, with no file-writing redirect, substitution, env prefix or path to the program. Those run at once: nothing is sent to Jev and nobody waits.
- **The detector is a hint and a fallback.** `rushdino_security::shell_danger::dangerous` reads the command's words, past quoting, chaining, wrappers (`sudo`, `env`, `nohup`, `xargs`, `sh -c`) and flag clusters, and returns why it looks dangerous, or nothing. Its reason goes to Jev as context. When Jev cannot answer (no key, an error, no answer within two seconds), a flagged command waits for the user and any other runs.
- **The question is a card in Main's chat** naming the agent, the command and why it needs an OK, with Allow or Deny; the reason is the detector's when it flagged the command, else "looks like it could do harm that cannot be undone". A typed answer fails the command with that text. A delegate's card goes to the chat of the run it works for, not to its own conversation. A run with no chat to ask in, such as a cron job, fails the command and says so.
- **What leaves the machine.** The command, cut to 4000 bytes with known credentials and secret-shaped text redacted, and the working directory.
- **Every agent, the same rule.** Main, Project PMs and teammates are treated alike; there are no levels, patterns or settings. `coding_agent` always starts Claude Code with `--permission-mode acceptEdits` and a permission prompt, so each `Bash` call goes through the same check and its other tools run.
- **Not covered.** File tools are already confined to the workspace. `exec.process` of a command task runs in its own confined domain and is not checked. `bash` also runs inside a write fence (ADR 0018), which bounds a command this judgment misses.

## Amends ADR 0016

"Tool calls, shell commands and coding-agent runs go ahead without asking" holds except for a command Jev rates risky, or one the detector flags while Jev cannot answer. The rest of ADR 0016 is unchanged: the user is asked only through cards in the chat, never for a secret.

## Consequences

- No state is stored and no setting exists; the rule changes with the Jev question, the 0.5 threshold and the detector.
- Jev's verdict decides while it answers: a command it rates safe runs even if the detector flagged it, and a dangerous command it rates safe runs.
- Every shell command that is not plainly read-only waits up to two seconds for Jev when a TypeSafe key is set.
- A background or cron run whose command is risky, or flagged while Jev cannot answer, cannot ask, so the command fails.
- The coding agent's `coding_agents.permission_mode` setting does not exist.
