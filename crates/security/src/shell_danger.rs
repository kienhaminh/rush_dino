//! Shell commands an agent should not run without the user's OK.
//!
//! Best effort on the words of a command: it reads quoting, chaining and common wrappers, not what
//! a program does. A dangerous command it does not recognise runs.

#[cfg(test)]
#[path = "shell_danger_tests.rs"]
mod tests;

const MAX_DEPTH: u8 = 3;
const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "fish"];
const INTERPRETERS: [&str; 9] = [
    "sh", "bash", "zsh", "dash", "ksh", "python", "python3", "node", "ruby",
];
const FETCHERS: [&str; 3] = ["curl", "wget", "fetch"];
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
/// Wrappers that run the next command, with the flags that take a value.
const WRAPPERS: [(&str, &[&str]); 9] = [
    ("env", &["-u", "-C", "-S"]),
    ("command", &[]),
    ("builtin", &[]),
    ("exec", &[]),
    ("nohup", &[]),
    ("time", &[]),
    ("nice", &["-n"]),
    ("timeout", &["-s", "-k"]),
    ("xargs", &["-n", "-I", "-P", "-L", "-s", "-d", "-E", "-a"]),
];

/// Why running `command` needs the user's OK, or `None` when it does not.
pub fn dangerous(command: &str) -> Option<&'static str> {
    classify(command, 0)
}

/// Whether `command` is only a few read-only programs, chained or piped, with nothing that writes a
/// file, runs another program or expands a substitution: safe to run without judging it.
pub fn plain(command: &str) -> bool {
    plain_with(command, read_only)
}

/// Whether `command` is plain and none of its programs reads a file's contents: safe to run
/// unjudged even where no fence keeps the runtime's credentials closed (ADR 0017).
pub fn plain_without_contents(command: &str) -> bool {
    plain_with(command, |name, args| {
        matches!(
            name,
            "cd" | "pwd"
                | "ls"
                | "stat"
                | "df"
                | "echo"
                | "printf"
                | "which"
                | "whoami"
                | "id"
                | "uname"
                | "basename"
                | "dirname"
                | "realpath"
                | "true"
                | "false"
        ) && read_only(name, args)
    })
}

fn plain_with(command: &str, allowed: impl Fn(&str, &[&str]) -> bool) -> bool {
    if ["$(", "`", "<(", ">("]
        .iter()
        .any(|text| command.contains(text))
    {
        return false;
    }
    parse(command).iter().all(|segment| {
        let mut words: Vec<&str> = Vec::new();
        let mut at = 0;
        while let Some(word) = segment.words.get(at).map(String::as_str) {
            at += 1;
            let target = segment.words.get(at).map(String::as_str);
            match word {
                "2>&1" | ">/dev/null" | "1>/dev/null" | "2>/dev/null" | "&>/dev/null" => {}
                ">" | "1>" | "2>" if target == Some("/dev/null") => at += 1,
                _ => words.push(word),
            }
        }
        if words.iter().any(|word| word.contains(['<', '>'])) {
            return false;
        }
        let Some((name, args)) = words.split_first() else {
            return true;
        };
        !name.contains(['/', '=']) && allowed(name, args)
    })
}

/// Whether `command` is one plain `rushdino process <action> ...` call: the server judges the
/// command a `process start` runs as it would judge the same command in `bash`, so the call
/// itself needs no judging (ADR 0060). Anything chained, substituted or redirected is not one.
pub fn background_process_control(command: &str) -> bool {
    if ["$(", "`", "<(", ">("]
        .iter()
        .any(|text| command.contains(text))
    {
        return false;
    }
    let segments = parse(command);
    let [segment] = segments.as_slice() else {
        return false;
    };
    let words = &segment.words;
    words.len() >= 3
        && words[0] == "rushdino"
        && matches!(words[1].as_str(), "process" | "processes")
        && !command.trim_end().ends_with('&')
        && !words.iter().any(|word| word.contains(['<', '>']))
}

fn read_only(name: &str, args: &[&str]) -> bool {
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
    let help_path = args.len() <= 3
        || matches!(args, ["workflow", "run", _, _])
        || matches!(
            args,
            ["project" | "projects", "library" | "spec" | "folder", _, _]
        );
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
    if let [scope @ ("task" | "run"), action, rest @ ..] = args {
        if matches!(
            (*scope, *action),
            ("task", "list" | "get") | ("run", "get" | "wait")
        ) {
            return task_run_read_only(scope, action, rest);
        }
    }
    let (rest, positionals, values, switches): (&[&str], usize, &[&str], &[&str]) = match args {
        ["status" | "health" | "doctor", rest @ ..] | ["updates", "status", rest @ ..] => {
            (rest, 0, &[], &[])
        }
        ["workflow" | "agent" | "agents" | "skill" | "skills" | "cron" | "env", "get", rest @ ..] => {
            (rest, 1, &[], &[])
        }
        ["workflow" | "agent" | "agents" | "skill" | "skills" | "cron" | "env", "list", rest @ ..]
        | ["skill" | "skills", "catalog", rest @ ..]
        | ["workflow", "run", "list", rest @ ..] => (rest, 0, &[], &[]),
        ["workflow", "run", "get", rest @ ..] => (rest, 1, &[], &[]),
        ["project" | "projects", "list", rest @ ..] => (rest, 0, &[], &[]),
        ["project" | "projects", "get", rest @ ..] => (rest, 1, &["--project-id"], &[]),
        ["project" | "projects", "folder", "list", rest @ ..] => (rest, 0, &["--project-id"], &[]),
        ["project" | "projects", "workflow" | "conversation", "list", rest @ ..] => {
            (rest, 1, &[], &[])
        }
        ["project" | "projects", "checks", rest @ ..] => (rest, 0, &["--dir"], &[]),
        ["project" | "projects", "spec", "list", rest @ ..]
        | ["project" | "projects", "library", "documents" | "marks" | "uploads", rest @ ..] => {
            (rest, 0, &["--project"], &[])
        }
        ["project" | "projects", "spec", "get", rest @ ..]
        | ["project" | "projects", "library", "upload-text", rest @ ..] => {
            (rest, 1, &["--project"], &[])
        }
        ["project" | "projects", "library", "read", rest @ ..] => {
            (rest, 1, &["--project", "--root"], &[])
        }
        ["session" | "sessions", "list", rest @ ..] => (rest, 0, &["--project"], &["--global"]),
        ["session" | "sessions", "get", rest @ ..] => (rest, 1, &[], &[]),
        ["session" | "sessions", "search", rest @ ..] => (rest, 1, &["--project", "--limit"], &[]),
        ["session" | "sessions", "history", rest @ ..] | ["cron", "runs", rest @ ..] => {
            (rest, 1, &["--limit"], &[])
        }
        ["run" | "runs", "list", rest @ ..] => (rest, 0, &["--state", "--limit"], &[]),
        ["env", "logs", rest @ ..] => (rest, 1, &["--service", "--lines"], &[]),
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
        ["worktree", "list", rest @ ..] => (rest, 0, &["--project", "--folder"], &[]),
        ["skill-proposal", "list", rest @ ..] => (rest, 0, &["--scope"], &[]),
        ["config", "get", rest @ ..] => (rest, 1, &[], &[]),
        ["memory", "search", rest @ ..] => (rest, 1, &["--project", "--layer", "--limit"], &[]),
        ["knowledge", "search", rest @ ..] => (rest, 1, &["--project", "--limit"], &[]),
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
        ["environment", "get", rest @ ..] => (rest, 0, &["--environment-id"], &[]),
        ["execution", "get" | "wait", rest @ ..] => (
            rest,
            0,
            &[
                "--execution-id",
                "--stdout-offset",
                "--stderr-offset",
                "--max-bytes",
                "--cursor",
                "--timeout-ms",
            ],
            &[],
        ),
        ["artifact", "get", rest @ ..] => (
            rest,
            0,
            &["--artifact-id", "--offset-bytes", "--max-bytes"],
            &[],
        ),
        ["artifact", "list", rest @ ..] => {
            (rest, 0, &["--invocation-id", "--cursor", "--limit"], &[])
        }
        ["files", "find" | "search", rest @ ..] => (
            rest,
            0,
            &[
                "--workspace-id",
                "--pattern",
                "--query",
                "--glob",
                "--cursor",
                "--limit",
            ],
            &[],
        ),
        ["files", "read", rest @ ..] => (
            rest,
            0,
            &[
                "--workspace-id",
                "--path",
                "--offset-bytes",
                "--max-bytes",
                "--expected-digest",
            ],
            &[],
        ),
        ["workspace", "status", rest @ ..] => (rest, 0, &["--workspace-id", "--limit"], &[]),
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
        if values.contains(&flag) || matches!(flag, "--request-id" | "--task-id") {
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

fn task_run_read_only(scope: &str, action: &str, args: &[&str]) -> bool {
    let mut words = args.iter();
    let mut seen = std::collections::BTreeSet::new();
    while let Some(word) = words.next() {
        let (flag, inline) = word
            .split_once('=')
            .map_or((*word, None), |(flag, value)| (flag, Some(value)));
        let allowed = match flag {
            "--request-id" => true,
            "--id" => action != "list",
            "--project-id" => scope == "task" && action == "list",
            "--until" | "--timeout-ms" => scope == "run" && action == "wait",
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
    action == "list" || seen.contains("--id")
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

fn classify(command: &str, depth: u8) -> Option<&'static str> {
    if depth > MAX_DEPTH {
        return None;
    }
    let squeezed = command.to_ascii_lowercase().replace("<( ", "<(");
    if squeezed.contains("<(curl") || squeezed.contains("<(wget") {
        return Some("runs downloaded code");
    }
    let mut fetched = false;
    for segment in parse(command) {
        let program = Command::of(&segment.words);
        if !segment.piped {
            fetched = false;
        }
        if segment.piped && fetched && program.is_some_and(|c| INTERPRETERS.contains(&c.name)) {
            return Some("runs downloaded code");
        }
        fetched |= program.is_some_and(|c| FETCHERS.contains(&c.name));
        if let Some(reason) = program
            .and_then(|command| rule(&command, depth))
            .or_else(|| sensitive(&segment.words))
        {
            return Some(reason);
        }
    }
    None
}

struct Segment {
    words: Vec<String>,
    piped: bool,
}

#[derive(Default)]
struct Lexer {
    segments: Vec<Segment>,
    words: Vec<String>,
    word: String,
    in_word: bool,
    pipe_next: bool,
}

impl Lexer {
    fn push(&mut self, c: char) {
        self.in_word = true;
        self.word.push(c);
    }

    fn end_word(&mut self) {
        if self.in_word {
            self.words.push(std::mem::take(&mut self.word));
            self.in_word = false;
        }
    }

    fn end_segment(&mut self) {
        self.end_word();
        if !self.words.is_empty() {
            self.segments.push(Segment {
                words: std::mem::take(&mut self.words),
                piped: std::mem::take(&mut self.pipe_next),
            });
        }
    }
}

/// Splits on unquoted `; & | ( ) `` ` and newlines; quotes group a word and are dropped.
fn parse(command: &str) -> Vec<Segment> {
    let mut lexer = Lexer::default();
    let mut chars = command.chars().peekable();
    let mut previous = ' ';
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                lexer.in_word = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    lexer.word.push(q);
                }
            }
            '"' => {
                lexer.in_word = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => lexer.word.extend(chars.next()),
                        _ => lexer.word.push(q),
                    }
                }
            }
            '\\' => {
                lexer.in_word = true;
                lexer.word.extend(chars.next());
            }
            ' ' | '\t' => lexer.end_word(),
            '&' if matches!(previous, '>' | '<') => lexer.push(c),
            ';' | '\n' | '&' | '(' | ')' | '`' => lexer.end_segment(),
            '|' => {
                lexer.end_segment();
                if chars.peek() == Some(&'|') {
                    chars.next();
                } else {
                    lexer.pipe_next = true;
                }
            }
            _ => lexer.push(c),
        }
        previous = c;
    }
    lexer.end_segment();
    lexer.segments
}

#[derive(Clone, Copy)]
struct Command<'a> {
    name: &'a str,
    args: &'a [String],
}

impl<'a> Command<'a> {
    /// The program of a segment, past leading `VAR=value` words and wrappers such as `env` or `xargs`.
    fn of(words: &'a [String]) -> Option<Self> {
        let mut at = 0;
        loop {
            let word = words.get(at)?;
            if word.contains('=') && !word.starts_with('-') {
                at += 1;
                continue;
            }
            let name = word.rsplit('/').next().unwrap_or(word);
            let Some((_, valued)) = WRAPPERS.iter().find(|(wrapper, _)| *wrapper == name) else {
                return Some(Self {
                    name,
                    args: &words[at + 1..],
                });
            };
            at += 1;
            while let Some(flag) = words.get(at) {
                let takes_value = valued.contains(&flag.as_str());
                let option = flag.starts_with('-') || (name == "env" && flag.contains('='));
                if !(option || name == "timeout" && flag.parse::<f64>().is_ok()) {
                    break;
                }
                at += 1 + usize::from(takes_value);
            }
        }
    }

    fn flag(&self, short: char, long: &str) -> bool {
        self.args.iter().any(|arg| {
            arg == long
                || (arg.starts_with('-') && !arg.starts_with("--") && arg[1..].contains(short))
        })
    }
}

fn rule(command: &Command, depth: u8) -> Option<&'static str> {
    let name = command.name;
    match name {
        "sudo" | "doas" | "su" => Some("runs as another user"),
        "rm" if command.flag('r', "--recursive") || command.flag('R', "--recursive") => {
            Some("deletes files recursively")
        }
        "shred" => Some("deletes files recursively"),
        "find" if find_deletes(command.args) => Some("deletes files recursively"),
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
        "git" => git(command.args),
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
        _ if SHELLS.contains(&name) => nested_shell(command, depth),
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
        ["kill-switch", "release", ..] => Some("releases the kill switch"),
        ["project" | "projects", "delete", ..]
        | ["skill" | "skills", "remove", ..]
        | ["agent" | "agents", "delete", ..]
        | ["task" | "tasks", "delete", ..]
        | ["workflow", "delete", ..]
        | ["cron", "delete", ..] => Some("deletes data"),
        ["env", "rm", ..] => Some("removes an Environment's worktree"),
        ["project", "folder", "unlink", ..] => Some("unlinks a Project folder"),
        ["config", "set", key, ..] if key.starts_with("security") => {
            Some("changes security settings")
        }
        _ => None,
    }
}

fn find_deletes(args: &[String]) -> bool {
    args.iter().enumerate().any(|(at, arg)| {
        arg == "-delete"
            || (matches!(arg.as_str(), "-exec" | "-execdir")
                && args
                    .get(at + 1)
                    .is_some_and(|next| matches!(next.as_str(), "rm" | "rmdir" | "shred")))
    })
}

fn git(args: &[String]) -> Option<&'static str> {
    let mut at = 0;
    while let Some(word) = args.get(at) {
        if !word.starts_with('-') {
            break;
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
    match sub {
        "reset" if has("--hard") => Some("discards git work"),
        "clean" if cluster('f') || has("--force") => Some("discards git work"),
        "branch" if cluster('D') => Some("discards git work"),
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

fn nested_shell(command: &Command, depth: u8) -> Option<&'static str> {
    let at = command
        .args
        .iter()
        .position(|a| a.starts_with('-') && !a.starts_with("--") && a[1..].contains('c'))?;
    classify(command.args.get(at + 1)?, depth + 1)
}

fn sensitive(words: &[String]) -> Option<&'static str> {
    words
        .iter()
        .any(|word| {
            let word = word.to_ascii_lowercase();
            SENSITIVE.iter().any(|path| word.contains(path))
        })
        .then_some("touches secrets or system files")
}
