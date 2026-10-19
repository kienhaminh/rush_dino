//! Checks planner-written scripts before they run: syntax, names that are not
//! bound in the script worker, and literal `rd.call` arguments against each
//! command's closed input schema. Every finding fails at runtime for certain.
use oxc_allocator::Allocator;
use oxc_ast::ast::{Argument, Expression, ObjectExpression, ObjectPropertyKind};
use oxc_ast_visit::{walk, Visit};
use oxc_diagnostics::OxcDiagnostic;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use rushdino_common::{commands::Catalog, orchestration::WorkflowGraph};
use serde_json::Value;

/// The globals of the QuickJS worker (`Context::full`), plus the function's
/// own `arguments`; scripts receive `input` and `rd` as parameters.
const GLOBALS: &[&str] = &[
    "AggregateError",
    "Array",
    "ArrayBuffer",
    "Atomics",
    "BigInt",
    "BigInt64Array",
    "BigUint64Array",
    "Boolean",
    "DOMException",
    "DataView",
    "Date",
    "Error",
    "EvalError",
    "FinalizationRegistry",
    "Float16Array",
    "Float32Array",
    "Float64Array",
    "Function",
    "Infinity",
    "Int16Array",
    "Int32Array",
    "Int8Array",
    "InternalError",
    "Iterator",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "Promise",
    "Proxy",
    "RangeError",
    "ReferenceError",
    "Reflect",
    "RegExp",
    "Set",
    "SharedArrayBuffer",
    "String",
    "Symbol",
    "SyntaxError",
    "TypeError",
    "URIError",
    "Uint16Array",
    "Uint32Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "WeakMap",
    "WeakRef",
    "WeakSet",
    "arguments",
    "decodeURI",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "escape",
    "eval",
    "globalThis",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
    "performance",
    "queueMicrotask",
    "undefined",
    "unescape",
];

/// Problems in every script of a planned graph, each prefixed with where it is.
pub(super) fn graph_problems(graph: &WorkflowGraph, catalog: &Catalog) -> Vec<String> {
    let mut sources = Vec::new();
    for node in &graph.nodes {
        if let Some(script) = &node.script {
            sources.push((format!("node {} script", node.id), &script.source));
        }
        if let Some(validator) = &node.validator {
            sources.push((format!("node {} validator", node.id), &validator.source));
        }
    }
    if let Some(validator) = &graph.validator {
        sources.push(("final validator".to_owned(), &validator.source));
    }
    sources
        .into_iter()
        .flat_map(|(place, source)| {
            problems(source, catalog)
                .into_iter()
                .map(move |problem| format!("{place}: {problem}"))
        })
        .collect()
}

/// Problems in one script body, with 1-based line numbers of the body.
pub(super) fn problems(source: &str, catalog: &Catalog) -> Vec<String> {
    // The worker runs the body as `new AsyncFunction("input", "rd", '"use strict";\n' + source)`.
    let wrapped = format!("(async function (input, rd) {{\"use strict\";\n{source}\n}});");
    let line = |offset: usize| wrapped[..offset.min(wrapped.len())].matches('\n').count();
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::script()).parse();
    let syntax = |errors: Vec<OxcDiagnostic>| -> Vec<String> {
        errors
            .into_iter()
            .map(|error| {
                let at = error
                    .labels
                    .as_ref()
                    .and_then(|labels| labels.first())
                    .map(|label| line(label.offset()));
                match at {
                    Some(at) => format!("line {at}: syntax error: {}", error.message),
                    None => format!("syntax error: {}", error.message),
                }
            })
            .collect()
    };
    if parsed.panicked || !parsed.errors.is_empty() {
        return syntax(parsed.errors);
    }
    let built = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .build(&parsed.program);
    let mut found = syntax(built.errors);
    let scoping = built.semantic.scoping();
    let mut unbound: Vec<(usize, String)> = scoping
        .root_unresolved_references()
        .iter()
        .filter(|(name, _)| !GLOBALS.contains(&name.as_str()))
        .map(|(name, references)| {
            let first = references
                .iter()
                .map(|id| {
                    built
                        .semantic
                        .reference_span(scoping.get_reference(*id))
                        .start
                })
                .min()
                .unwrap_or_default();
            (line(first as usize), name.as_str().to_owned())
        })
        .collect();
    unbound.sort();
    found.extend(unbound.into_iter().map(|(at, name)| {
        let hint = if name == "inputs" {
            "; a script receives only `input` and `rd`, and a validator reads `input.inputs`"
        } else {
            "; a script receives only `input`, `rd` and the JavaScript built-ins"
        };
        format!("line {at}: `{name}` is not defined{hint}")
    }));
    let mut calls = Calls {
        catalog,
        found: Vec::new(),
    };
    calls.visit_program(&parsed.program);
    found.extend(
        calls
            .found
            .into_iter()
            .map(|(offset, problem)| format!("line {}: {problem}", line(offset as usize))),
    );
    found
}

/// Literal `rd.call` commands and arguments that the command would refuse.
struct Calls<'c> {
    catalog: &'c Catalog,
    found: Vec<(u32, String)>,
}

impl<'a> Visit<'a> for Calls<'_> {
    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        if call.callee.is_specific_member_access("rd", "call") {
            if let Some(Argument::StringLiteral(id)) = call.arguments.first() {
                match self.catalog.command(id.value.as_str()) {
                    None => self.found.push((
                        call.span.start,
                        format!("rd.call('{}'): no such command", id.value),
                    )),
                    Some(command) => {
                        if let Some(Argument::ObjectExpression(args)) = call.arguments.get(1) {
                            for problem in arguments(args, &command.input_schema) {
                                self.found.push((
                                    args.span.start,
                                    format!("rd.call('{}'): {problem}", id.value),
                                ));
                            }
                        }
                    }
                }
            }
        }
        walk::walk_call_expression(self, call);
    }
}

/// Literal keys and values of `args` the closed `schema` rejects.
fn arguments(args: &ObjectExpression<'_>, schema: &Value) -> Vec<String> {
    let properties = schema["properties"].as_object();
    let closed = schema["additionalProperties"] == Value::Bool(false);
    let mut found = Vec::new();
    let mut given = Vec::new();
    let mut complete = true;
    for property in &args.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            complete = false;
            continue;
        };
        let Some(key) = property.key.static_name().filter(|_| !property.computed) else {
            complete = false;
            continue;
        };
        given.push(key.to_string());
        // Commands decode optional arguments as `Option`, so `null` leaves one unset.
        let required = schema["required"]
            .as_array()
            .is_some_and(|r| r.iter().any(|k| k == key.as_ref()));
        if matches!(property.value, Expression::NullLiteral(_)) && !required {
            continue;
        }
        match properties.and_then(|p| p.get(key.as_ref())) {
            Some(field) => {
                if let Some(problem) = value_problem(&property.value, field) {
                    found.push(format!("`{key}` {problem}"));
                }
            }
            None if closed => {
                let known: Vec<&str> = properties
                    .into_iter()
                    .flat_map(|p| p.keys().map(String::as_str))
                    .collect();
                found.push(format!(
                    "unknown argument `{key}`; it takes {}",
                    known.join(", ")
                ));
            }
            None => {}
        }
    }
    if complete {
        for required in schema["required"].as_array().into_iter().flatten() {
            let Some(required) = required.as_str() else {
                continue;
            };
            if !given.iter().any(|key| key == required) {
                found.push(format!("missing required argument `{required}`"));
            }
        }
    }
    found
}

/// Why a literal `value` cannot match `schema`, if it is a literal that cannot.
fn value_problem(value: &Expression<'_>, schema: &Value) -> Option<String> {
    let (kind, literal) = match value {
        Expression::StringLiteral(s) => ("string", Some(Value::from(s.value.as_str()))),
        Expression::TemplateLiteral(_) => ("string", None),
        Expression::NumericLiteral(n) => (
            if n.value.fract() == 0.0 {
                "integer"
            } else {
                "number"
            },
            serde_json::Number::from_f64(n.value).map(Value::Number),
        ),
        Expression::BooleanLiteral(b) => ("boolean", Some(Value::Bool(b.value))),
        Expression::NullLiteral(_) => ("null", Some(Value::Null)),
        Expression::ObjectExpression(_) => ("object", None),
        Expression::ArrayExpression(_) => ("array", None),
        _ => return None,
    };
    let types: Vec<&str> = match &schema["type"] {
        Value::String(t) => vec![t.as_str()],
        Value::Array(ts) => ts.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let fits = |t: &str| t == kind || (t == "number" && kind == "integer");
    if !types.is_empty() && !types.iter().any(|t| fits(t)) {
        return Some(format!("must be {}, not {kind}", types.join(" or ")));
    }
    let literal = literal?;
    if let Some(allowed) = schema["enum"].as_array() {
        if !allowed.contains(&literal) {
            let allowed: Vec<String> = allowed.iter().map(Value::to_string).collect();
            return Some(format!(
                "must be one of {}, not {literal}",
                allowed.join(", ")
            ));
        }
    }
    let number = literal.as_f64()?;
    if let Some(max) = schema["maximum"].as_f64().filter(|max| number > *max) {
        return Some(format!("must be at most {max}, not {literal}"));
    }
    if let Some(min) = schema["minimum"].as_f64().filter(|min| number < *min) {
        return Some(format!("must be at least {min}, not {literal}"));
    }
    None
}

#[cfg(test)]
#[path = "script_lint_tests.rs"]
mod tests;
