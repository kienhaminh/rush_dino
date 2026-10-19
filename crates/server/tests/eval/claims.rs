//! The first check of a generated document: every path, command, identifier,
//! commit hash and quote it states must exist in the sources it was written
//! from. One fabricated claim fails the scenario before the judge runs.

use std::collections::BTreeSet;
use std::path::Path;

/// What a document may cite: the files of its fixture, their text, and the
/// commands the fixture accepts.
pub struct Sources {
    files: BTreeSet<String>,
    text: String,
    commands: Vec<String>,
}

/// Programs whose command lines are checked against the sources.
const PROGRAMS: &[&str] = &[
    "make", "python", "python3", "pip", "pip3", "git", "npm", "npx", "node", "curl", "pytest",
    "uv", "cargo",
];

/// File extensions that make a token read as a path.
const EXTENSIONS: &[&str] = &[
    ".py", ".md", ".toml", ".json", ".yaml", ".yml", ".txt", ".cfg", ".ini", ".csv", ".ts", ".js",
    ".sh", ".lock", ".env",
];

impl Sources {
    /// Every file under `folder` (outside `.git`), its text, and `commands`.
    pub fn of(folder: &Path, commands: &[&str]) -> Self {
        let mut files = BTreeSet::new();
        let mut text = String::new();
        for entry in walkdir::WalkDir::new(folder)
            .into_iter()
            .filter_entry(|e| e.file_name() != ".git")
            .flatten()
            .filter(|e| e.file_type().is_file())
        {
            let relative = entry.path().strip_prefix(folder).unwrap();
            files.insert(relative.to_string_lossy().into_owned());
            if let Ok(body) = std::fs::read_to_string(entry.path()) {
                text.push_str(&body);
                text.push('\n');
            }
        }
        Self {
            files,
            text,
            commands: commands.iter().map(|c| normalize(c)).collect(),
        }
    }

    /// Adds text the document may cite that is not a file, such as `git log`.
    pub fn with_text(mut self, extra: &str) -> Self {
        self.text.push('\n');
        self.text.push_str(extra);
        self
    }

    /// Whether `name` is a dotted path to a real definition, such as
    /// `core.models.Movement` for `class Movement` in `core/models.py`: its
    /// last part is a word of the sources and every other part is a word of
    /// the sources or a folder or module of the fixture.
    fn dotted(&self, name: &str) -> bool {
        let words: BTreeSet<&str> = self
            .text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .collect();
        let modules: BTreeSet<&str> = self
            .files
            .iter()
            .flat_map(|f| f.split('/'))
            .map(|part| part.split('.').next().unwrap_or(part))
            .collect();
        let parts: Vec<&str> = name.split('.').collect();
        let (last, rest) = parts.split_last().unwrap();
        name.contains('.')
            && words.contains(last)
            && rest
                .iter()
                .all(|part| words.contains(part) || modules.contains(part))
    }

    /// Whether at least half the distinct words of `phrase` are words of the
    /// sources: a quoted phrase in the writer's own words, such as a reading
    /// key, cites nothing.
    fn borrows(&self, phrase: &str) -> bool {
        let source = words(&self.text);
        let quoted = words(phrase);
        quoted.iter().filter(|w| source.contains(*w)).count() * 2 >= quoted.len()
    }

    /// The document's claims that the sources do not hold.
    pub fn fabrications(&self, document: &str) -> Vec<String> {
        let text = normalize(&self.text);
        let mut found = Vec::new();
        for claim in claims(document) {
            let real = match &claim {
                Claim::Path(path) => {
                    let bare = without_line(path.trim_start_matches("./")).trim_end_matches('/');
                    missing(bare)
                        || self.files.contains(bare)
                        || self
                            .files
                            .iter()
                            .any(|f| f.starts_with(&format!("{bare}/")))
                        || self.text.contains(bare)
                }
                Claim::Identifier(name) => self.text.contains(name.as_str()) || self.dotted(name),
                Claim::Hash(hash) => {
                    let hash = hash.to_ascii_lowercase();
                    self.text.to_ascii_lowercase().contains(&hash)
                }
                Claim::Command(command) => {
                    let command = normalize(command);
                    let wanted = head(&command);
                    generic(&command)
                        || self.commands.contains(&command)
                        || text.contains(&command)
                        || self.commands.iter().any(|c| head(c) == wanted)
                }
                Claim::Quote(quote) => text.contains(&normalize(quote)),
                Claim::Phrase(phrase) => text.contains(&normalize(phrase)) || !self.borrows(phrase),
            };
            if !real {
                found.push(claim.to_string());
            }
        }
        found.sort();
        found.dedup();
        found
    }
}

#[derive(Debug, PartialEq)]
enum Claim {
    Path(String),
    Identifier(String),
    Hash(String),
    Command(String),
    /// A blockquote: always a citation.
    Quote(String),
    /// Inline quoted text: a citation only when it borrows the sources' words.
    Phrase(String),
}

impl std::fmt::Display for Claim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Claim::Path(v) => write!(f, "path {v}"),
            Claim::Identifier(v) => write!(f, "name {v}"),
            Claim::Hash(v) => write!(f, "commit {v}"),
            Claim::Command(v) => write!(f, "command {v}"),
            Claim::Quote(v) | Claim::Phrase(v) => write!(f, "quote \"{v}\""),
        }
    }
}

/// The checkable claims of a Markdown document: command lines in shell code
/// blocks, inline code spans, commit hashes, and quotes of 20+ characters.
fn claims(document: &str) -> Vec<Claim> {
    let mut claims = Vec::new();
    let mut fence: Option<String> = None;
    for line in document.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            fence = match fence {
                Some(_) => None,
                None => Some(rest.trim().to_ascii_lowercase()),
            };
            continue;
        }
        if let Some(language) = &fence {
            let shell = matches!(language.as_str(), "" | "bash" | "sh" | "shell" | "console");
            let command = trimmed.trim_start_matches("$ ");
            if shell && is_command(command) {
                claims.push(Claim::Command(command.to_string()));
            }
            continue;
        }
        for span in inline_code(line) {
            claims.extend(classify(&span));
        }
        let prose = strip_inline_code(line);
        claims.extend(hashes(&prose).into_iter().map(Claim::Hash));
        claims.extend(quotes(&prose).into_iter().map(Claim::Phrase));
        if let Some(quote) = trimmed.strip_prefix("> ") {
            if quote.chars().count() >= 20 && !quote.starts_with('*') {
                claims.push(Claim::Quote(quote.trim_matches('"').to_string()));
            }
        }
    }
    claims
}

/// `path` without a trailing `:line`, `:line:column` or a list of lines and
/// ranges, as in `shop/api.py:42`, `shop/api.py:10-18` or `shop/api.py:7,36-63`,
/// and without a `?query`.
fn without_line(path: &str) -> &str {
    let mut bare = path.split('?').next().unwrap_or(path);
    for _ in 0..2 {
        match bare.rsplit_once(':') {
            Some((rest, n))
                if n.split(',').all(|part| {
                    is_line(part)
                        || part
                            .split_once('-')
                            .is_some_and(|(a, b)| is_line(a) && is_line(b))
                }) =>
            {
                bare = rest
            }
            _ => break,
        }
    }
    bare
}

fn is_line(n: &str) -> bool {
    !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())
}

/// Whether `path` names a route only to show what a missing one returns, such
/// as `/api/unknown` beside a 404: it claims nothing exists.
pub fn missing(path: &str) -> bool {
    let last = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    [
        "unknown",
        "missing",
        "nonexistent",
        "does-not-exist",
        "not-found",
    ]
    .contains(&last)
}

/// What a command runs, without its arguments: `make test`, `python3 -m
/// shop`, `pip install shop`, `curl`. A command whose head an allowed command
/// shares is real whatever its flags, so `python3 -m shop serve --port 9000`
/// passes when `python3 -m shop` is allowed, and `make deploy` fails when only
/// `make test` is.
fn head(command: &str) -> String {
    let words: Vec<&str> = command.split_whitespace().collect();
    let take = match words.as_slice() {
        [_, "-m", ..] | [_, "install", ..] => 3,
        ["curl", ..] => 1,
        _ => 2,
    };
    words[..take.min(words.len())].join(" ")
}

/// Commands any checkout accepts, which cite nothing in it: common git
/// subcommands, and a program asked for its version or help.
fn generic(command: &str) -> bool {
    let all: Vec<&str> = command.split_whitespace().collect();
    if let [_, flag] = all.as_slice() {
        if ["--version", "-v", "--help", "-h"].contains(flag) {
            return true;
        }
    }
    let mut words = command.split_whitespace();
    words.next() == Some("git")
        && words.next().is_some_and(|sub| {
            [
                "clone", "checkout", "switch", "status", "log", "diff", "pull", "fetch", "add",
                "commit", "push", "branch", "show",
            ]
            .contains(&sub)
        })
}

fn is_command(line: &str) -> bool {
    line.split_whitespace()
        .next()
        .is_some_and(|program| PROGRAMS.contains(&program))
}

/// The claim one inline code span makes, if any.
fn classify(span: &str) -> Option<Claim> {
    let span = span.trim();
    if span.is_empty() {
        return None;
    }
    if is_command(span) {
        return Some(Claim::Command(span.to_string()));
    }
    if span.starts_with('{') || span.starts_with('[') {
        // A JSON body such as `{"error":"NotFound","detail":"/api/x"}` cites no path.
        return None;
    }
    if span.contains(char::is_whitespace) {
        // An endpoint such as `GET /api/orders` cites its path.
        let mut words = span.split_whitespace();
        let (method, path) = (words.next()?, words.next()?);
        let http = ["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&method);
        return (http && words.next().is_none() && path.starts_with('/'))
            .then(|| Claim::Path(path.to_string()));
    }
    if is_hash(span) {
        return Some(Claim::Hash(span.to_string()));
    }
    if span.contains('/') || EXTENSIONS.iter().any(|e| span.ends_with(e)) {
        return Some(Claim::Path(span.to_string()));
    }
    let name = span.trim_end_matches("()");
    let identifier = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        && (name.contains('_') || name.contains('.') || span.ends_with("()"));
    identifier.then(|| Claim::Identifier(name.to_string()))
}

fn inline_code(line: &str) -> Vec<String> {
    line.split('`')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, span)| span.to_string())
        .collect()
}

fn strip_inline_code(line: &str) -> String {
    line.split('`')
        .enumerate()
        .filter(|(i, _)| i % 2 == 0)
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_hash(word: &str) -> bool {
    (7..=40).contains(&word.len())
        && word.chars().all(|c| c.is_ascii_hexdigit())
        && word.chars().any(|c| c.is_ascii_digit())
        && word.chars().any(|c| c.is_ascii_alphabetic())
}

fn hashes(prose: &str) -> Vec<String> {
    prose
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| is_hash(word))
        .map(str::to_string)
        .collect()
}

/// Text inside straight or curly double quotes, 20 characters or longer.
fn quotes(prose: &str) -> Vec<String> {
    let unified = prose.replace(['“', '”'], "\"");
    unified
        .split('"')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, quote)| quote.trim().to_string())
        .filter(|quote| quote.chars().count() >= 20)
        .collect()
}

/// The distinct lowercase words of `text`.
fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Lowercase with runs of whitespace collapsed, so wrapping does not matter.
fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources() -> (tempfile::TempDir, Sources) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("shop/api")).unwrap();
        std::fs::write(
            dir.path().join("shop/api/orders.py"),
            "def list_orders():\n    \"\"\"GET /api/orders returns every order.\"\"\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("Makefile"),
            "test:\n\tpython3 -m unittest\n",
        )
        .unwrap();
        let sources =
            Sources::of(dir.path(), &["make test"]).with_text("a1b2c3d4e5 feat: add orders");
        (dir, sources)
    }

    #[test]
    fn real_claims_pass() {
        let (_dir, sources) = sources();
        let document = "Run tests:\n\n```bash\ngit clone https://example.com/shop.git\nmake test\npython3 -m unittest\npython3 --version\n```\n\n\
            See `shop/api/orders.py:2`, `shop/api/orders.py:1-2`, `shop/api/orders.py:1,2-2` and `shop.api.orders.list_orders()`.\n\
            An unknown route such as `GET /api/unknown?x=1` returns `{\"error\":\"NotFound\",\"detail\":\"/api/unknown\"}`.\n\
            `shop/api/orders.py` defines `list_orders()` for `GET /api/orders`, added in a1b2c3d.\n\
            The docstring says \"GET /api/orders returns every order.\"\n\
            Each line reads \"module bên trái import module bên phải\".\n";
        assert_eq!(sources.fabrications(document), Vec::<String>::new());
    }

    #[test]
    fn invented_claims_fail() {
        let (_dir, sources) = sources();
        let document = "```bash\nmake deploy\n```\n\
            See `shop/api/payments.py`, `shop.api.orders.refund_order`, `refund_order()` and `DELETE /api/orders/1` from 9f8e7d6c.\n\
            > The orders API is rate limited to 100 requests.\n\
            It says \"GET /api/orders returns every order quickly.\"\n";
        assert_eq!(
            sources.fabrications(document),
            vec![
                "command make deploy",
                "commit 9f8e7d6c",
                "name refund_order",
                "name shop.api.orders.refund_order",
                "path /api/orders/1",
                "path shop/api/payments.py",
                "quote \"GET /api/orders returns every order quickly.\"",
                "quote \"The orders API is rate limited to 100 requests.\"",
            ]
        );
    }

    #[test]
    fn prose_and_plain_code_are_not_claims() {
        assert!(
            claims("Use `True` or `config` here; it is \"short\".\n```python\nx = 1\n```")
                .is_empty()
        );
    }
}
