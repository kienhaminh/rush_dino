use super::{clip, is_failure, is_location};

fn noise(prefix: &str, count: usize) -> Vec<String> {
    (0..count)
        .map(|i| format!("   {prefix} crate-{i} v0.1.{i} (/work/crates/crate-{i})"))
        .collect()
}

#[test]
fn short_output_is_returned_whole() {
    assert_eq!(clip("ok\n", 1_000), "ok\n");
}

#[test]
fn a_compiler_error_in_the_cut_middle_survives_with_its_location() {
    let mut lines = noise("Compiling", 400);
    lines.push("error[E0308]: mismatched types".into());
    lines.push("  --> crates/agent/src/lib.rs:12:5".into());
    lines.push("   |".into());
    lines.push("12 |     let x: u32 = \"no\";".into());
    lines.extend(noise("Checking", 400));
    lines.push("error: could not compile `agent` due to 1 previous error".into());
    let text = lines.join("\n");
    let clipped = clip(&text, 4_000);

    assert!(clipped.chars().count() <= 4_000, "{}", clipped.len());
    assert!(clipped.starts_with("   Compiling crate-0 "), "{clipped}");
    assert!(
        clipped.contains(
            "error[E0308]: mismatched types\n  --> crates/agent/src/lib.rs:12:5\n   |\n12 |"
        ),
        "{clipped}"
    );
    assert!(
        clipped.trim_end().ends_with("due to 1 previous error"),
        "{clipped}"
    );
    assert!(clipped.contains("lines omitted ...]"), "{clipped}");
}

#[test]
fn failed_tests_and_panics_are_kept_before_bare_locations() {
    let mut lines = noise("test ok", 300);
    lines.push("thread 'store::saves' panicked at src/store.rs:40:9:".into());
    lines.push("assertion `left == right` failed".into());
    lines.extend(noise("test ok", 300));
    lines.push("FAIL src/app.test.ts > renders".into());
    lines.extend(noise("test ok", 300));
    let text = lines.join("\n");
    let clipped = clip(&text, 3_000);

    assert!(clipped.chars().count() <= 3_000);
    assert!(
        clipped.contains("panicked at src/store.rs:40:9"),
        "{clipped}"
    );
    assert!(
        clipped.contains("assertion `left == right` failed"),
        "{clipped}"
    );
    assert!(
        clipped.contains("FAIL src/app.test.ts > renders"),
        "{clipped}"
    );
}

#[test]
fn the_bound_holds_when_failures_outnumber_the_budget() {
    let lines: Vec<String> = (0..5_000)
        .map(|i| format!("error: problem {i} in src/file_{i}.rs:{i}:1"))
        .collect();
    let text = lines.join("\n");
    let clipped = clip(&text, 20_000);
    assert!(
        clipped.chars().count() <= 20_000,
        "{}",
        clipped.chars().count()
    );
    assert!(clipped.starts_with("error: problem 0 "));
    assert!(clipped.trim_end().ends_with("src/file_4999.rs:4999:1"));
}

#[test]
fn very_long_lines_are_cut_and_few_lines_clip_by_character() {
    let mut lines = noise("Compiling", 50);
    lines.push(format!("error: {}", "x".repeat(5_000)));
    lines.extend(noise("Compiling", 50));
    let clipped = clip(&lines.join("\n"), 3_000);
    assert!(clipped.contains("error: xxx"));
    assert!(clipped.contains("x…"), "{clipped}");

    let one_line = "a".repeat(10_000);
    let clipped = clip(&one_line, 1_000);
    assert!(clipped.contains("9000 characters omitted"), "{clipped}");

    // Cuts fall on character boundaries.
    let vietnamese = "đ".repeat(3_000);
    let clipped = clip(&vietnamese, 1_000);
    assert!(clipped.starts_with(&"đ".repeat(500)));
}

#[test]
fn failure_and_location_lines_are_recognised() {
    for line in [
        "error[E0425]: cannot find value `x`",
        "test result: FAILED. 1 passed; 2 failed",
        "thread 'main' panicked at 'boom'",
        "Traceback (most recent call last):",
        " FAIL  src/a.test.ts",
        "  ✗ renders the header",
    ] {
        assert!(is_failure(line), "{line}");
    }
    assert!(!is_failure("   Compiling serde v1.0.0"));
    for line in [
        "  --> src/main.rs:3:5",
        "src/app.ts:10:2 - error TS2322",
        "  File \"app/models.py\", line 42, in save",
        "at Object.<anonymous> (tests/a.test.js:7:11)",
    ] {
        assert!(is_location(line), "{line}");
    }
    assert!(!is_location("Finished dev profile in 3.2s"));
    assert!(!is_location("time: 12:30"));
}
