//! The environment a bot's command starts with: the server's own variables, kept only when they
//! are known to steer ordinary tools (locale, toolchains, package managers, proxies and the
//! certificates they trust) and never when their name or value looks like a credential. A
//! token the operator exported before starting RushDino stays with the server.
use std::ffi::OsString;

/// Variables kept by exact name (compared in upper case, as Windows does).
const NAMES: &[&str] = &[
    // The session.
    "HOME",
    "USER",
    "LOGNAME",
    "USERNAME",
    "SHELL",
    "HOSTNAME",
    "LANG",
    "LANGUAGE",
    "TZ",
    "TERM",
    "COLORTERM",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "NO_COLOR",
    "FORCE_COLOR",
    "CLICOLOR",
    "TMPDIR",
    "TMP",
    "TEMP",
    "EDITOR",
    "VISUAL",
    "PAGER",
    "LESS",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "__CF_USER_TEXT_ENCODING",
    "CI",
    "DEBIAN_FRONTEND",
    // Kept until git pushes go through the server: SSH keys stay usable through the agent.
    "SSH_AUTH_SOCK",
    // Compilers and linkers.
    "DEVELOPER_DIR",
    "SDKROOT",
    "CC",
    "CXX",
    "AR",
    "LD",
    "CFLAGS",
    "CXXFLAGS",
    "CPPFLAGS",
    "LDFLAGS",
    "PKG_CONFIG_PATH",
    "LD_LIBRARY_PATH",
    "LIBRARY_PATH",
    "CPATH",
    "MANPATH",
    "INFOPATH",
    // Language toolchains and version managers.
    "JAVA_HOME",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "MAVEN_OPTS",
    "MAVEN_HOME",
    "M2_HOME",
    "GRADLE_OPTS",
    "GRADLE_USER_HOME",
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "ANDROID_NDK_HOME",
    "GOPATH",
    "GOROOT",
    "GOBIN",
    "GOPROXY",
    "GOFLAGS",
    "GOPRIVATE",
    "GONOPROXY",
    "GONOSUMDB",
    "GOCACHE",
    "GOMODCACHE",
    "GOTOOLCHAIN",
    "GOENV",
    "GOWORK",
    "GO111MODULE",
    "CGO_ENABLED",
    "NVM_DIR",
    "NVM_BIN",
    "NVM_INC",
    "PYENV_ROOT",
    "PYENV_VERSION",
    "VIRTUAL_ENV",
    "CONDA_PREFIX",
    "CONDA_DEFAULT_ENV",
    "CONDA_EXE",
    "VOLTA_HOME",
    "ASDF_DIR",
    "ASDF_DATA_DIR",
    "SDKMAN_DIR",
    "RBENV_ROOT",
    "GEM_HOME",
    "GEM_PATH",
    "COREPACK_HOME",
    "CHROME_BIN",
    "CHROME_PATH",
    "DOCKER_HOST",
    "DOCKER_CONTEXT",
    "DOCKER_DEFAULT_PLATFORM",
    "DOCKER_BUILDKIT",
    // Git's identity and prompts (not its config overrides, which can carry auth headers).
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_EDITOR",
    "GIT_PAGER",
    "GIT_TERMINAL_PROMPT",
    // Windows.
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "SYSTEMDRIVE",
    "HOMEDRIVE",
    "HOMEPATH",
    "USERDOMAIN",
    "COMPUTERNAME",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "PROCESSOR_IDENTIFIER",
    "OS",
    "PUBLIC",
    "ALLUSERSPROFILE",
];

/// Variables kept by the start of their name: whole families of tool settings.
const PREFIXES: &[&str] = &[
    "LC_",
    "XDG_",
    "CARGO_",
    "RUSTUP_",
    "RUST_",
    "HOMEBREW_",
    "NODE_",
    "NPM_CONFIG_",
    "YARN_",
    "PNPM_",
    "BUN_",
    "DENO_",
    "PIP_",
    "PYTHON",
    "UV_",
    "POETRY_",
    "PLAYWRIGHT_",
    "PUPPETEER_",
];

/// Variables kept by a part of their name: where network traffic goes and which certificates
/// it trusts. Without them, commands behind a proxy lose the network.
const PARTS: &[&str] = &[
    "PROXY",
    "CA_CERT",
    "CACERT",
    "CAINFO",
    "CA_BUNDLE",
    "CERT_FILE",
    "CERT_DIR",
    "_CERT",
];

/// Never kept, whatever list matched: XDG's runtime folder and the session bus lead to keyrings
/// and agents that hand out secrets.
const NEVER: &[&str] = &[
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "GPG_AGENT_INFO",
];

/// A part of a name that marks a credential, which no list above overrides.
const SECRET_PARTS: &[&str] = &[
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "CREDENTIAL",
    "APIKEY",
    "API_KEY",
    "ACCESS_KEY",
    "PRIVATE_KEY",
    "AUTH",
    "COOKIE",
];

/// Whether a bot's command keeps the server's variable `name` with `value`.
pub fn keeps(name: &str, value: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    if NEVER.contains(&upper.as_str()) {
        return false;
    }
    let routes_network = upper.contains("PROXY");
    let listed = NAMES.contains(&upper.as_str())
        || PREFIXES.iter().any(|prefix| upper.starts_with(prefix))
        || PARTS.iter().any(|part| upper.contains(part));
    if !listed {
        return false;
    }
    if upper != "SSH_AUTH_SOCK" && SECRET_PARTS.iter().any(|part| upper.contains(part)) {
        return false;
    }
    // A URL with a password (`https://user:pass@host`) is a credential whatever its name, except
    // in a proxy setting the command needs to reach the network at all.
    routes_network || !has_url_password(value)
}

/// The server's variables a bot's command keeps (see [`keeps`]).
pub fn inherited() -> Vec<(OsString, OsString)> {
    inherited_from(std::env::vars_os())
}

/// [`inherited`] over `vars`.
pub fn inherited_from(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    vars.into_iter()
        .filter(|(name, value)| {
            name.to_str().is_some_and(|name| {
                // A value that is not text cannot hold a URL the check above would recognize.
                keeps(name, value.to_str().unwrap_or_default())
            })
        })
        .collect()
}

fn has_url_password(value: &str) -> bool {
    value.match_indices("://").any(|(at, _)| {
        let rest = &value[at + 3..];
        let authority = rest
            .split(|c: char| c == '/' || c == '?' || c == '#' || c.is_whitespace())
            .next()
            .unwrap_or_default();
        authority
            .rsplit_once('@')
            .is_some_and(|(userinfo, _)| userinfo.contains(':'))
    })
}

#[cfg(test)]
#[path = "bot_env_tests.rs"]
mod tests;
