//! Every API path the CLI's commands call is a route the server registers (`api_routes::ROUTES`),
//! with the method the call uses where the source names it. Writes
//! `$CARGO_TARGET_TMPDIR/cli_routes.json`.
//!
//! Failure modes this guards:
//! - a command calls a path the server never had or no longer has (it fails for everyone);
//! - a command calls a registered path with a method the route does not serve;
//! - a path is built in a way this scan cannot read, so it would escape the check.
use std::path::{Path, PathBuf};

use rushdino_server::api_routes::ROUTES;
use serde_json::json;

const METHODS: [(&str, &str); 5] = [
    (".get(", "GET"),
    (".post(", "POST"),
    (".put(", "PUT"),
    (".patch(", "PATCH"),
    (".delete(", "DELETE"),
];

struct Call {
    at: String,
    method: Option<&'static str>,
    path: String,
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read CLI sources") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && !path.to_string_lossy().ends_with("_tests.rs")
        {
            out.push(path);
        }
    }
}

/// `const NAME: &str = "/api/...";` declarations, so `format!("{NAME}/...")` resolves.
fn route_consts(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("const ")?;
            let (name, value) = rest.split_once(": &str = \"")?;
            let value = value.strip_suffix("\";")?;
            value
                .starts_with("/api/")
                .then(|| (name.to_owned(), value.to_owned()))
        })
        .collect()
}

/// The method of the client call this literal is an argument of, when it is in the same
/// statement.
fn method_before(text: &str, at: usize) -> Option<&'static str> {
    let start = text[..at].rfind([';', '}']).map_or(0, |i| i + 1);
    let window = &text[start..at];
    METHODS
        .iter()
        .filter_map(|(call, method)| window.rfind(call).map(|i| (i, *method)))
        .max_by_key(|(i, _)| *i)
        .map(|(_, method)| method)
}

/// A path as segments: a `{...}` placeholder becomes `*`; the query is dropped.
fn normalize(path: &str, consts: &[(String, String)]) -> String {
    let mut path = path.to_owned();
    for (name, value) in consts {
        path = path.replace(&format!("{{{name}}}"), value);
    }
    let path = path.split('?').next().unwrap_or_default();
    path.split('/')
        .map(|segment| if segment.contains('{') { "*" } else { segment })
        .collect::<Vec<_>>()
        .join("/")
}

fn matches(route: &str, path: &str) -> bool {
    let route: Vec<&str> = route.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    let mut i = 0;
    while i < route.len() {
        let want = route[i];
        if want.starts_with('*') {
            return path.len() > i;
        }
        let Some(got) = path.get(i) else {
            return false;
        };
        let ok = if want.starts_with(':') {
            true
        } else {
            *got == want
        };
        if !ok {
            return false;
        }
        i += 1;
    }
    path.len() == route.len()
}

fn calls() -> Vec<Call> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    files.sort();
    let mut calls = Vec::new();
    let mut unreadable = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("read source");
        let consts = route_consts(&text);
        let name = file.strip_prefix(&root).unwrap().display().to_string();
        let line_of = |at: usize| text[..at].matches('\n').count() + 1;
        let mut starts: Vec<usize> = text.match_indices("\"/api/").map(|(i, _)| i).collect();
        for (const_name, _) in &consts {
            starts.extend(
                text.match_indices(&format!("\"{{{const_name}}}"))
                    .map(|(i, _)| i),
            );
        }
        starts.sort_unstable();
        for at in starts {
            let body = &text[at + 1..];
            let end = body.find('"').expect("closing quote");
            calls.push(Call {
                at: format!("{name}:{}", line_of(at)),
                method: method_before(&text, at),
                path: normalize(&body[..end], &consts),
            });
        }
        // Any other mention of an API path is built some way this scan cannot follow.
        for (at, _) in text.match_indices("/api/") {
            let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
            let is_comment = text[line_start..at].trim_start().starts_with("//");
            if !is_comment && !text[..at].ends_with('"') {
                unreadable.push(format!("{name}:{}", line_of(at)));
            }
        }
    }
    assert!(
        unreadable.is_empty(),
        "API paths this check cannot read; start the literal with \"/api/\" or a route const: {unreadable:?}"
    );
    calls
}

#[test]
fn every_cli_api_call_names_a_registered_route() {
    let calls = calls();
    // The scan must see the paths built each way the commands build them.
    for expected in [
        "/api/runs/*/abort",
        "/api/sessions/*/runs",
        "/api/background-processes/*/logs",
        "/api/commands/v1/invoke",
        "/api/agent-tools/*",
        "/api/dreams/skill-proposals",
        "/api/dreams/skill-proposals/*/decision",
        "/api/projects/*/library/documents",
        "/api/projects/*/library/documents/text",
        "/api/projects/*/library/marks",
        "/api/projects/*/library/uploads",
        "/api/projects/*/library/uploads/*/text",
    ] {
        assert!(
            calls.iter().any(|call| call.path == expected),
            "the scan missed {expected}"
        );
    }
    assert!(calls.len() >= 60, "only {} calls found", calls.len());

    let mut evidence = Vec::new();
    let mut missing = Vec::new();
    for call in &calls {
        let routes: Vec<_> = ROUTES
            .iter()
            .filter(|route| matches(route.path, &call.path))
            .collect();
        let served = routes
            .iter()
            .find(|route| call.method.is_none_or(|method| route.method == method));
        match served {
            Some(route) => evidence.push(json!({
                "at": call.at, "method": call.method, "path": call.path,
                "route": route.path, "access": format!("{:?}", route.access),
            })),
            None => missing.push(format!(
                "{} {} {} (registered methods: {:?})",
                call.at,
                call.method.unwrap_or("?"),
                call.path,
                routes.iter().map(|route| route.method).collect::<Vec<_>>()
            )),
        }
    }
    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli_routes.json"),
        serde_json::to_string_pretty(&json!({ "calls": evidence, "missing": missing })).unwrap(),
    )
    .expect("write artifact");
    assert!(
        missing.is_empty(),
        "CLI calls with no route:\n{}",
        missing.join("\n")
    );
}
