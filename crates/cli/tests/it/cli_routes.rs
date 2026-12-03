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

const METHODS: [(&str, &str); 6] = [
    (".get(", "GET"),
    (".post(", "POST"),
    (".post_retry_transport(", "POST"),
    (".put(", "PUT"),
    (".patch(", "PATCH"),
    (".delete(", "DELETE"),
];

struct Call {
    at: String,
    method: Option<&'static str>,
    path: String,
    literal_keys: Option<Vec<String>>,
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

/// Extracts top-level string keys from an inline `json!({ "key": ... })` payload inside a client
/// call window, ignoring nested objects and non-literal builders (`Value::Object(...)`, vars).
fn literal_json_keys_after(text: &str, path_end: usize) -> Option<Vec<String>> {
    let tail = &text[path_end..];
    let stmt_end = tail.find(';').unwrap_or(tail.len());
    let window = &tail[..stmt_end];
    let marker = window.find("json!({")?;
    let after_open = &window[marker + "json!({".len()..];
    let mut keys = Vec::new();
    let mut depth_brace = 1usize;
    let mut depth_bracket = 0usize;
    let mut depth_paren = 0usize;
    let mut chars = after_open.char_indices().peekable();
    let mut expect_key = true;
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => {
                let is_top_key =
                    expect_key && depth_brace == 1 && depth_bracket == 0 && depth_paren == 0;
                let mut key = String::new();
                while let Some((_, c)) = chars.next() {
                    if c == '\\' {
                        let _ = chars.next();
                        continue;
                    }
                    if c == '"' {
                        break;
                    }
                    if is_top_key {
                        key.push(c);
                    }
                }
                if is_top_key && !key.is_empty() {
                    let rest = after_open[idx + key.len() + 2..].trim_start();
                    if rest.starts_with(':') {
                        keys.push(key);
                        expect_key = false;
                    }
                }
            }
            '{' => depth_brace += 1,
            '}' => {
                depth_brace -= 1;
                if depth_brace == 0 {
                    break;
                }
            }
            '[' => depth_bracket += 1,
            ']' => depth_bracket = depth_bracket.saturating_sub(1),
            '(' => depth_paren += 1,
            ')' => depth_paren = depth_paren.saturating_sub(1),
            ',' if depth_brace == 1 && depth_bracket == 0 && depth_paren == 0 => {
                expect_key = true;
            }
            _ => {}
        }
    }
    Some(keys)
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
                literal_keys: literal_json_keys_after(&text, at + 1 + end + 1),
            });
        }
        for (const_name, const_val) in &consts {
            for (method_call, _) in METHODS {
                for suffix in [",", ")"] {
                    let pat = format!("{method_call}{const_name}{suffix}");
                    for (call_at, _) in text.match_indices(&pat) {
                        let arg_at = call_at + method_call.len();
                        calls.push(Call {
                            at: format!("{name}:{}", line_of(arg_at)),
                            method: method_before(&text, arg_at),
                            path: normalize(const_val, &consts),
                            literal_keys: literal_json_keys_after(
                                &text,
                                arg_at + const_name.len(),
                            ),
                        });
                    }
                }
            }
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
        "/api/search/memory",
        "/api/search/history",
        "/api/agents/main",
    ] {
        assert!(
            calls.iter().any(|call| call.path == expected),
            "the scan missed {expected}"
        );
    }
    assert!(
        calls
            .iter()
            .any(|call| call.path == "/api/background-processes" && call.method == Some("POST")),
        "the scan must detect post_retry_transport on /api/background-processes as POST"
    );
    assert!(calls.len() >= 35, "only {} calls found", calls.len());

    let mut evidence = Vec::new();
    let mut missing = Vec::new();
    let mut body_mismatches = Vec::new();
    for call in &calls {
        let routes: Vec<_> = ROUTES
            .iter()
            .filter(|route| matches(route.path, &call.path))
            .collect();
        let served = routes
            .iter()
            .find(|route| call.method.is_none_or(|method| route.method == method));
        match served {
            Some(route) => {
                if let (Some(keys), Some(schema_fn)) = (&call.literal_keys, route.body_schema) {
                    let schema = schema_fn();
                    let props = schema["properties"].as_object();
                    let required: Vec<&str> = schema["required"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str())
                        .collect();
                    for key in keys {
                        if !props.is_some_and(|p| p.contains_key(key)) {
                            body_mismatches.push(format!(
                                "{} {} {}: unknown literal body key `{key}` (schema properties: {:?})",
                                call.at,
                                route.method,
                                route.path,
                                props.map(|p| p.keys().collect::<Vec<_>>())
                            ));
                        }
                    }
                    for req in required {
                        if !keys.iter().any(|k| k == req) {
                            body_mismatches.push(format!(
                                "{} {} {}: missing required literal body key `{req}` (sent: {:?})",
                                call.at, route.method, route.path, keys
                            ));
                        }
                    }
                }
                evidence.push(json!({
                    "at": call.at, "method": call.method, "path": call.path,
                    "route": route.path,
                    "literalKeys": call.literal_keys,
                    "hasBodySchema": route.body_schema.is_some(),
                }));
            }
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
        serde_json::to_string_pretty(&json!({
            "calls": evidence,
            "missing": missing,
            "bodyMismatches": body_mismatches,
        }))
        .unwrap(),
    )
    .expect("write artifact");
    assert!(
        missing.is_empty(),
        "CLI calls with no route:\n{}",
        missing.join("\n")
    );
    assert!(
        body_mismatches.is_empty(),
        "CLI request bodies disagree with server route schemas:\n{}",
        body_mismatches.join("\n")
    );
}

#[test]
fn every_cli_write_route_exposes_a_valid_body_schema_contract() {
    let contracts: &[(&str, &str, &[&str], &[&str])] = &[
        (
            "POST",
            "/api/images",
            &["prompt", "name", "provider", "resolution", "aspectRatio"],
            &["prompt", "name"],
        ),
        ("POST", "/api/pair/approve", &["code"], &["code"]),
        ("POST", "/api/pair/deny", &["code"], &["code"]),
        ("POST", "/api/search/:kind", &["args"], &["args"]),
        (
            "POST",
            "/api/agents",
            &[
                "name",
                "displayName",
                "description",
                "systemPrompt",
                "tools",
                "skills",
                "profileId",
                "model",
                "effort",
                "create",
            ],
            &["name"],
        ),
        ("POST", "/api/agents/:id/assign", &["message"], &["message"]),
        (
            "POST",
            "/api/tasks",
            &[
                "title",
                "description",
                "status",
                "priority",
                "assignedAgent",
                "expectedProof",
                "labels",
            ],
            &["title"],
        ),
        (
            "PATCH",
            "/api/tasks/:id",
            &[
                "title",
                "description",
                "status",
                "priority",
                "assignedAgent",
                "expectedProof",
                "labels",
            ],
            &[],
        ),
        ("POST", "/api/tasks/:id/dispatch", &["agentId"], &[]),
        (
            "POST",
            "/api/background-processes",
            &[
                "operationId",
                "command",
                "cwd",
                "name",
                "maxLifetimeSecs",
                "idleTimeoutSecs",
            ],
            &["command"],
        ),
        (
            "POST",
            "/api/background-processes/:id/wait",
            &["forOutput", "since", "timeoutSecs"],
            &[],
        ),
        (
            "POST",
            "/api/skills",
            &["name", "description", "instructions", "tools"],
            &["name", "description", "instructions"],
        ),
        ("POST", "/api/spaces/install", &["source"], &["source"]),
        ("POST", "/api/spaces/:id/toggle", &["enabled"], &[]),
        (
            "PATCH",
            "/api/spaces/build/sessions/:id",
            &["title", "status", "summary"],
            &[],
        ),
        (
            "POST",
            "/api/spaces/research/projects/:id/papers",
            &["title", "source", "url", "quote", "experimentId"],
            &["title"],
        ),
        (
            "PATCH",
            "/api/spaces/research/experiments/:id",
            &["title", "status", "hypothesis", "command", "summary"],
            &[],
        ),
        (
            "POST",
            "/api/spaces/research/experiments/:id/runs",
            &[
                "label",
                "backend",
                "status",
                "sessionsDone",
                "sessionsTotal",
                "metrics",
                "series",
            ],
            &[],
        ),
        (
            "PATCH",
            "/api/spaces/research/runs/:id",
            &[
                "label",
                "backend",
                "status",
                "sessionsDone",
                "sessionsTotal",
                "metrics",
                "series",
            ],
            &[],
        ),
        (
            "POST",
            "/api/spaces/office/pages",
            &["title", "section", "parentId", "markdown"],
            &[],
        ),
        (
            "PATCH",
            "/api/spaces/office/pages/:id",
            &["title", "properties", "blocks", "markdown", "trashed"],
            &[],
        ),
    ];

    for &(method, path, expected_props, expected_required) in contracts {
        let route = ROUTES
            .iter()
            .find(|r| r.method == method && r.path == path)
            .unwrap_or_else(|| panic!("missing registered route {method} {path}"));
        let schema_fn = route
            .body_schema
            .unwrap_or_else(|| panic!("route {method} {path} must declare body_schema"));
        let schema = schema_fn();
        let props = schema["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("route {method} {path} schema missing properties: {schema}"));
        for key in expected_props {
            assert!(
                props.contains_key(*key),
                "route {method} {path} schema missing property `{key}`; got {:?}",
                props.keys().collect::<Vec<_>>()
            );
        }
        let required: Vec<&str> = schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .collect();
        for req in expected_required {
            assert!(
                required.contains(req),
                "route {method} {path} schema missing required field `{req}`; got {required:?}"
            );
        }
    }
}
