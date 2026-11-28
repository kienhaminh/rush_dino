use super::{
    classify,
    parser::Command,
    scope::{
        find_targets_inside_workspace, is_safe_workspace_target, rm_targets_inside_workspace,
        WorkspaceScope,
    },
};

pub(super) const MAX_DEPTH: u8 = 3;
const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "fish"];
pub(super) const INTERPRETERS: [&str; 9] = [
    "sh", "bash", "zsh", "dash", "ksh", "python", "python3", "node", "ruby",
];
pub(super) const FETCHERS: [&str; 3] = ["curl", "wget", "fetch"];
const SENSITIVE: [&str; 21] = [
    ".ssh/",
    "/.ssh",
    ".aws/",
    ".gnupg",
    ".netrc",
    ".npmrc",
    ".git-credentials",
    ".docker/config.json",
    ".config/gh/",
    ".pypirc",
    ".config/gcloud",
    ".kube/config",
    "library/keychains",
    "id_rsa",
    "id_ed25519",
    "/etc/shadow",
    "/etc/sudoers",
    ".zshrc",
    ".bashrc",
    ".zprofile",
    ".bash_profile",
];

pub(super) fn read_only(name: &str, args: &[&str]) -> bool {
    let short = |flag: char| {
        args.iter()
            .any(|arg| arg.starts_with('-') && !arg.starts_with("--") && arg[1..].contains(flag))
    };
    let long = |prefix: &str| args.iter().any(|arg| arg.starts_with(prefix));
    match name {
        "cd" | "ls" | "pwd" | "echo" | "cat" | "head" | "tail" | "wc" | "grep" | "which"
        | "whoami" | "id" | "uname" | "basename" | "dirname" | "realpath" | "stat" | "du"
        | "df" | "cut" | "tr" | "diff" | "cmp" | "true" | "false" => true,
        "printf" => !short('v'),
        "rg" => !long("--pre"),
        "sort" => !short('o') && !long("--output") && !long("--compress-program"),
        "date" => {
            !short('s')
                && !long("--set")
                && args
                    .iter()
                    .all(|arg| arg.starts_with('+') || arg.starts_with('-'))
        }
        "tree" => !short('o') && !long("--output"),
        "find" => !args.iter().any(|arg| {
            matches!(
                *arg,
                "-exec"
                    | "-execdir"
                    | "-ok"
                    | "-okdir"
                    | "-delete"
                    | "-fprint"
                    | "-fprint0"
                    | "-fprintf"
                    | "-fls"
            )
        }),
        "git" => git_read_only(args),
        "rushdino" => cli_read_only(args),
        _ => false,
    }
}

fn cli_read_only(args: &[&str]) -> bool {
    // Help before any command arguments cannot launch a trailing shell payload.
    let help_path = args.len() <= 3;
    if args
        .last()
        .is_some_and(|arg| matches!(*arg, "--help" | "-h"))
        && help_path
        && args[..args.len() - 1]
            .iter()
            .all(|arg| !arg.starts_with('-'))
    {
        return true;
    }
    if let ["run", action @ ("get" | "wait"), rest @ ..] = args {
        return run_read_only(action, rest);
    }
    let (rest, positionals, values, switches): (&[&str], usize, &[&str], &[&str]) = match args {
        ["status" | "health" | "doctor", rest @ ..] | ["updates", "status", rest @ ..] => {
            (rest, 0, &[], &[])
        }
        ["agent" | "agents" | "skill" | "skills", "get", rest @ ..] => (rest, 1, &[], &[]),
        ["agent" | "agents" | "skill" | "skills", "list", rest @ ..]
        | ["skill" | "skills", "catalog", rest @ ..] => (rest, 0, &[], &[]),
        ["session" | "sessions", "list", rest @ ..] => (rest, 0, &[], &[]),
        ["session" | "sessions", "get", rest @ ..] => (rest, 1, &[], &[]),
        ["session" | "sessions", "search", rest @ ..] => (rest, 1, &["--limit"], &[]),
        ["session" | "sessions", "history", rest @ ..] => (rest, 1, &["--limit"], &[]),
        ["run" | "runs", "list", rest @ ..] => (rest, 0, &["--state", "--limit"], &[]),
        ["process" | "processes", "list", rest @ ..] => (rest, 0, &[], &[]),
        ["process" | "processes", "status", rest @ ..] => (rest, 1, &[], &[]),
        ["process" | "processes", "logs", rest @ ..] => (
            rest,
            1,
            &["--tail", "--since", "--follow-for", "--grep", "--stream"],
            &[],
        ),
        ["process" | "processes", "wait", rest @ ..] => {
            (rest, 1, &["--for-output", "--timeout", "--since"], &[])
        }
        ["capabilities", rest @ ..] | ["space" | "spaces", "list", rest @ ..] => (rest, 0, &[], &[]),
        ["inspect", rest @ ..] => (rest, 1, &["--query", "-q"], &["--list"]),
        ["task" | "tasks", "list", rest @ ..] => {
            (rest, 0, &["--status", "--agent", "--q"], &[])
        }
        ["task" | "tasks", "get", rest @ ..] => (rest, 1, &[], &[]),
        ["build", "list", rest @ ..] => (rest, 0, &["--status"], &[]),
        ["build", "repos", rest @ ..] => (rest, 0, &[], &[]),
        ["build", "get", rest @ ..] => (rest, 1, &[], &[]),
        ["config", "get", rest @ ..] => (rest, 1, &[], &[]),
        ["memory", "search", rest @ ..] => (rest, 1, &["--limit"], &[]),
        ["catalog", "list", rest @ ..] => (
            rest,
            0,
            &["--scope", "--cursor", "--limit", "--available-only"],
            &[],
        ),
        ["catalog", "describe", rest @ ..] => (
            rest,
            0,
            &["--command-id", "--scope", "--contract-version"],
            &[],
        ),
        ["system", "health" | "status", rest @ ..] | ["machine", "status", rest @ ..] => {
            (rest, 0, &[], &[])
        }
        ["machine", "usage", rest @ ..] => (rest, 0, &["--path"], &[]),
        _ => return false,
    };
    let mut words = rest.iter();
    let mut positional_count = 0;
    while let Some(word) = words.next() {
        if matches!(*word, "--json" | "--help" | "-h") || switches.contains(word) {
            continue;
        }
        let (flag, inline) = word
            .split_once('=')
            .map_or((*word, None), |(flag, value)| (flag, Some(value)));
        if values.contains(&flag) || flag == "--request-id" {
            if inline
                .or_else(|| words.next().copied())
                .is_none_or(|value| value.is_empty() || value.starts_with('-'))
            {
                return false;
            }
        } else if word.starts_with('-') {
            return false;
        } else {
            positional_count += 1;
        }
    }
    positional_count <= positionals
}

fn run_read_only(action: &str, args: &[&str]) -> bool {
    let mut words = args.iter();
    let mut seen = std::collections::BTreeSet::new();
    while let Some(word) = words.next() {
        let (flag, inline) = word
            .split_once('=')
            .map_or((*word, None), |(flag, value)| (flag, Some(value)));
        let allowed = match flag {
            "--request-id" => true,
            "--id" => action != "list",
            "--until" | "--timeout-ms" => action == "wait",
            _ => false,
        };
        if !allowed || !seen.insert(flag) {
            return false;
        }
        let Some(value) = inline.or_else(|| words.next().copied()) else {
            return false;
        };
        if value.is_empty() || value.starts_with('-') {
            return false;
        }
        if flag == "--until" && !matches!(value, "actionable" | "terminal") {
            return false;
        }
        if flag == "--timeout-ms"
            && (!value.bytes().all(|byte| byte.is_ascii_digit())
                || !value.parse::<u64>().is_ok_and(|timeout| timeout <= 60_000))
        {
            return false;
        }
    }
    seen.contains("--id")
}

fn git_read_only(args: &[&str]) -> bool {
    let Some((sub, rest)) = args.split_first() else {
        return false;
    };
    match *sub {
        "status" | "log" | "diff" | "show" | "rev-parse" | "ls-files" | "blame" | "describe" => {
            !rest.iter().any(|arg| arg.starts_with("--output"))
        }
        "branch" => rest.iter().all(|arg| {
            matches!(
                *arg,
                "-a" | "-r" | "-v" | "-vv" | "--all" | "--remotes" | "--list" | "--show-current"
            )
        }),
        _ => false,
    }
}

pub(super) fn rule(
    command: &Command,
    depth: u8,
    scope: Option<WorkspaceScope<'_>>,
) -> Option<&'static str> {
    let name = command.name;
    match name {
        "sudo" | "doas" | "su" => Some("runs as another user"),
        "rm" if command.flag('r', "--recursive") || command.flag('R', "--recursive") => {
            if rm_targets_inside_workspace(command.args, scope) {
                None
            } else {
                Some("deletes files recursively")
            }
        }
        "shred" => Some("deletes files recursively"),
        "find" if find_deletes(command.args) => {
            if find_targets_inside_workspace(command.args, scope) {
                None
            } else {
                Some("deletes files recursively")
            }
        }
        "chmod" | "chown" | "chgrp" if command.flag('R', "--recursive") => {
            Some("changes permissions or owners recursively")
        }
        "chmod" if command.args.iter().any(|a| a == "777" || a == "a+rwx") => {
            Some("opens permissions to everyone")
        }
        "dd" if command.args.iter().any(|a| a.starts_with("of=")) => {
            Some("writes raw data to a disk or file")
        }
        "diskutil" | "fdisk" | "parted" | "gdisk" => Some("changes disks"),
        _ if name.starts_with("mkfs") || name.starts_with("newfs") => Some("changes disks"),
        "git" => git(command.args, scope),
        "kill"
            if command
                .args
                .iter()
                .any(|a| a == "-9" || a.eq_ignore_ascii_case("-kill")) =>
        {
            Some("force-stops processes")
        }
        "killall" | "pkill" => Some("force-stops processes"),
        "shutdown" | "reboot" | "halt" | "poweroff" | "launchctl" | "csrutil" | "spctl"
        | "tccutil" | "networksetup" | "scutil" | "pmset" | "iptables" | "ufw" | "pfctl" => {
            Some("changes the machine")
        }
        "systemctl"
            if !command.args.first().is_some_and(|a| {
                ["status", "is-active", "is-enabled", "show", "cat"].contains(&a.as_str())
                    || a.starts_with("list-")
            }) =>
        {
            Some("changes the machine")
        }
        "defaults"
            if command
                .args
                .first()
                .is_some_and(|a| a != "read" && a != "domains") =>
        {
            Some("changes the machine")
        }
        "crontab" if command.args != ["-l"] => Some("changes the machine"),
        "curl" if uploads(command.args) => Some("sends local data to another machine"),
        "scp" | "sftp" | "ssh" | "nc" | "ncat" | "netcat" | "socat" | "telnet" => {
            Some("sends local data to another machine")
        }
        "security" if command.args.first().is_some_and(|a| a != "help") => {
            Some("reads or changes the keychain")
        }
        "osascript" => Some("controls other apps"),
        "rushdino" => rushdino(command.args),
        _ if SHELLS.contains(&name) => nested_shell(command, depth, scope),
        "python" | "python3" | "node" | "ruby" | "perl" => command
            .args
            .iter()
            .any(|a| a.contains("rmtree") || a.contains("removedirs"))
            .then_some("deletes files recursively"),
        _ => None,
    }
}

fn rushdino(args: &[String]) -> Option<&'static str> {
    let mut words: Vec<&str> = args.iter().map(String::as_str).collect();
    if cli_read_only(&words) {
        return None;
    }
    words.retain(|word| !word.starts_with('-'));
    match words.as_slice() {
        ["reset", ..] => Some("deletes RushDino data"),
        ["uninstall", ..] => Some("removes RushDino"),
        _ => None,
    }
}

fn find_deletes(args: &[String]) -> bool {
    args.iter().enumerate().any(|(at, arg)| {
        arg == "-delete"
            || (matches!(arg.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir")
                && args.get(at + 1).is_some_and(|next| {
                    let base = next.rsplit('/').next().unwrap_or(next);
                    matches!(base, "rm" | "rmdir" | "shred")
                }))
    })
}

fn git(args: &[String], scope: Option<WorkspaceScope<'_>>) -> Option<&'static str> {
    let mut at = 0;
    let mut target_outside_workspace = false;
    while let Some(word) = args.get(at) {
        if !word.starts_with('-') {
            break;
        }
        if word == "-C" {
            if let (Some(dir), Some(s)) = (args.get(at + 1), scope) {
                if !is_safe_workspace_target(dir, s.workspace, s.cwd, true) {
                    target_outside_workspace = true;
                }
            } else {
                target_outside_workspace = true;
            }
        }
        at += 1 + usize::from(word == "-C" || word == "-c");
    }
    let sub = args.get(at)?.as_str();
    let rest = &args[at + 1..];
    let has = |flag: &str| rest.iter().any(|a| a == flag);
    let cluster = |letter: char| {
        rest.iter()
            .any(|a| a.starts_with('-') && !a.starts_with("--") && a[1..].contains(letter))
    };
    let in_fenced_worktree =
        scope.is_some_and(|s| s.worktree_fenced) && !target_outside_workspace;
    match sub {
        "reset" if has("--hard") && !in_fenced_worktree => Some("discards git work"),
        "clean" if (cluster('f') || has("--force")) && !in_fenced_worktree => {
            Some("discards git work")
        }
        "branch" if cluster('D') && !in_fenced_worktree => Some("discards git work"),
        "filter-branch" | "filter-repo" => Some("rewrites or deletes remote git history"),
        "push"
            if has("--force")
                || has("--force-with-lease")
                || has("--delete")
                || cluster('f')
                || cluster('d')
                || rest.iter().any(|a| a.starts_with(':')) =>
        {
            Some("rewrites or deletes remote git history")
        }
        _ => None,
    }
}

fn uploads(args: &[String]) -> bool {
    const FORM: [&str; 8] = [
        "-d",
        "-F",
        "--data",
        "--data-binary",
        "--data-raw",
        "--data-urlencode",
        "--form",
        "--json",
    ];
    args.iter().any(|a| a == "-T" || a == "--upload-file")
        || (args.iter().any(|a| FORM.contains(&a.as_str()))
            && args.iter().any(|a| a.starts_with('@') || a.contains("=@")))
}

fn nested_shell(
    command: &Command,
    depth: u8,
    scope: Option<WorkspaceScope<'_>>,
) -> Option<&'static str> {
    let at = command
        .args
        .iter()
        .position(|a| a.starts_with('-') && !a.starts_with("--") && a[1..].contains('c'))?;
    classify(command.args.get(at + 1)?, depth + 1, scope)
}

pub(super) fn sensitive(words: &[String]) -> Option<&'static str> {
    words
        .iter()
        .any(|word| {
            let word = word.to_ascii_lowercase();
            SENSITIVE.iter().any(|path| word.contains(path))
        })
        .then_some("touches secrets or system files")
}
