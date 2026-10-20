use serde_json::json;

use super::*;

#[test]
fn null_limits_leave_the_defaults() {
    let arguments = json!({"source": "return 1;", "input": null, "limits": null});
    if let Err(error) = parse_arguments::<ScriptArgs>(arguments) {
        panic!("null limits refused: {}", error.message);
    }
}
