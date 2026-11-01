import type { Environment, HandoffAction, HandoffPreflight } from "./api";

export const finalStates = ["handed_off", "discarded"] as const;

export function isFinal(environment: Pick<Environment, "state">) {
  return (finalStates as readonly string[]).includes(environment.state);
}

/** Why the server would refuse `action` now; empty when it may go ahead. */
export function handoffBlockers(
  action: HandoffAction,
  preflight: HandoffPreflight,
  base: string,
): string[] {
  const blockers: string[] = [];
  if (!base && action !== "discard")
    blockers.push("Choose the branch to hand off to.");
  if (action === "merge") {
    if (preflight.checkout_branch !== base)
      blockers.push(
        `Check out ${base || "the base branch"} in the project folder (it is on ${preflight.checkout_branch ?? "a detached HEAD"}).`,
      );
    if (preflight.checkout_dirty)
      blockers.push("Commit or stash the changes in the project folder.");
    if (preflight.worktree_dirty)
      blockers.push(
        "Commit the prototype's uncommitted changes on its branch.",
      );
  }
  if (action === "pull_request" && !preflight.pr_url) {
    if (!preflight.remote_url)
      blockers.push("The repository has no origin remote.");
    if (preflight.gh === "signed_out")
      blockers.push("Sign in to GitHub with `gh auth login`.");
  }
  return blockers;
}

/** Warnings that do not block a handoff but change what it carries. */
export function handoffWarnings(
  action: HandoffAction,
  preflight: HandoffPreflight,
): string[] {
  const warnings: string[] = [];
  if (preflight.stale)
    warnings.push(
      "The prototype runs an older commit than its branch; restart it to try the latest.",
    );
  if (preflight.worktree_dirty && action === "pull_request")
    warnings.push(
      "Uncommitted changes in the prototype are not in the pull request.",
    );
  if (preflight.worktree_dirty && action === "discard")
    warnings.push("Uncommitted changes in the prototype will be lost.");
  return warnings;
}

/** The server's `code: message` refusal without its code. */
export function refusalText(message: string) {
  return message.replace(/^[a-z_]+: /, "");
}

export function shortCommit(commit: string | null) {
  return commit ? commit.slice(0, 10) : "—";
}
