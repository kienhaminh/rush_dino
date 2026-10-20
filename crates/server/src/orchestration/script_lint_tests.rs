use super::*;

fn lint(source: &str) -> Vec<String> {
    problems(source, Catalog::compiled())
}

#[test]
fn a_script_using_only_its_parameters_and_built_ins_is_clean() {
    let source = "const run = await rd.call('exec.process', {workspaceId: input.workspaceId, \
        argv: ['/bin/ls', '-la'], timeoutMs: 60000, mode: 'oneshot'});\n\
        if (run.status !== 'accepted') throw new Error(JSON.stringify(run.error));\n\
        let cursor = 0, snapshot;\n\
        do { snapshot = await rd.call('execution.wait', {executionId: run.executionId, cursor, timeoutMs: 30000}); \
        cursor = snapshot.data.cursor; } while (!['succeeded', 'failed'].includes(snapshot.data.state));\n\
        const files = await Promise.all(['a.md', 'b.md'].map(path => rd.call('files.read', {workspaceId: input.workspaceId, path})));\n\
        rd.emit({count: files.length, arity: arguments.length});\n\
        return {listing: snapshot.data.output.stdout, at: Math.max(0, parseInt('1', 10))};";
    assert_eq!(lint(source), Vec::<String>::new());
}

#[test]
fn a_validator_reading_inputs_through_input_is_clean() {
    let source = "const out = JSON.parse(input.inputs.outputs.inspect); \
        return {passed: true, summary: 'ok', criteria: input.criteria.map(criterion => ({criterion, passed: true, evidence: []}))};";
    assert_eq!(lint(source), Vec::<String>::new());
}

#[test]
fn a_name_the_worker_does_not_bind_is_reported_on_its_line() {
    let found = lint("const a = 1;\nconst data = JSON.parse(inputs.outputs.x);\nconsole.log(a);");
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found[0].starts_with("line 2: `inputs` is not defined"),
        "{found:?}"
    );
    assert!(found[0].contains("input.inputs"), "{found:?}");
    assert!(
        found[1].starts_with("line 3: `console` is not defined"),
        "{found:?}"
    );
}

#[test]
fn a_syntax_error_is_reported_instead_of_names() {
    let found = lint("const a = ;\nreturn missing;");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("line 1: syntax error"), "{found:?}");
}

#[test]
fn literal_arguments_the_command_refuses_are_reported() {
    let found = lint(
        "await rd.call('exec.process', {workspaceId: 'w', argv: ['ls'], mode: 'sync'});\n\
         await rd.call('execution.wait', {executionId: 'e', timeoutMs: 60000});\n\
         await rd.call('files.read', {workspaceId: 'w', file: 'a.md'});\n\
         await rd.call('files.read', {workspaceId: 'w', path: {name: 'a.md'}});\n\
         await rd.call('shell.run', {});",
    );
    let expected = [
        "line 1: rd.call('exec.process'): `mode` must be one of",
        "line 2: rd.call('execution.wait'): `timeoutMs` must be at most 30000",
        "line 3: rd.call('files.read'): unknown argument `file`",
        "line 3: rd.call('files.read'): missing required argument `path`",
        "line 4: rd.call('files.read'): `path` must be string, not object",
        "line 5: rd.call('shell.run'): no such command",
    ];
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for (found, expected) in found.iter().zip(expected) {
        assert!(
            found.starts_with(expected),
            "{found} does not start with {expected}"
        );
    }
}

#[test]
fn arguments_built_at_runtime_are_left_to_the_command() {
    let found = lint(
        "const args = {workspaceId: 'w', path: input.path};\n\
         await rd.call('files.read', args);\n\
         await rd.call('files.read', {...args, maxBytes: 10});\n\
         await rd.call(input.command, {anything: true});",
    );
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn null_unsets_an_optional_argument_but_not_a_required_one() {
    let found = lint(
        "await rd.call('exec.process', {workspaceId: 'w', argv: ['ls'], cwd: null, env: null, timeoutMs: null, mode: 'oneshot'});\n\
         await rd.call('execution.wait', {executionId: 'e', cursor: null, stdoutOffset: null, stderrOffset: null});\n\
         await rd.call('execution.get', {executionId: 'e', stdoutOffset: null, stderrOffset: null});\n\
         await rd.call('execution.input', {executionId: 'e', sessionId: 's', data: null, encoding: null, closeInput: null});\n\
         await rd.call('exec.script', {source: 'return 1;', input: null, limits: null});\n\
         await rd.call('execution.wait', {executionId: null});\n\
         await rd.call('execution.wait', {executionId: 'e', curser: null});",
    );
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found[0].starts_with(
            "line 6: rd.call('execution.wait'): `executionId` must be string, not null"
        ),
        "{found:?}"
    );
    assert!(
        found[1].starts_with("line 7: rd.call('execution.wait'): unknown argument `curser`"),
        "{found:?}"
    );
}

/// The worker runs scripts in `Context::full` of the same `rquickjs`, and its
/// bridge binds no globals.
#[test]
fn the_globals_are_those_of_the_script_worker() {
    let runtime = rquickjs::Runtime::new().unwrap();
    let context = rquickjs::Context::full(&runtime).unwrap();
    let mut names: Vec<String> =
        context.with(|ctx| ctx.eval("Object.getOwnPropertyNames(globalThis)").unwrap());
    names.push("arguments".into());
    names.sort();
    let mut expected: Vec<&str> = GLOBALS.to_vec();
    expected.sort();
    assert_eq!(names, expected);
}
