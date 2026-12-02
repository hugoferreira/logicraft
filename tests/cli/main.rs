//! Runs the built application with `--test-vectors` on the shipped fixtures.
//! No window opens: the flag exits before the desktop starts.
use std::path::PathBuf;
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/vectors")
        .join(name)
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_logic-workbench"))
        .args(args)
        .output()
        .expect("the application starts")
}

#[test]
fn test_vectors_passes_on_the_pass_fixture() {
    let output = run(&["--test-vectors", fixture("dff-pass.dig").to_str().unwrap()]);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("[Full scan] D flip-flop: PASS (10 steps)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("[Changed signals] D flip-flop: PASS (10 steps)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("[Combinational plan] D flip-flop: PASS (10 steps)"),
        "{stdout}"
    );
}

#[test]
fn test_vectors_fails_on_the_fail_fixture_with_the_first_failure() {
    let output = run(&["--test-vectors", fixture("dff-fail.dig").to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("[Full scan] D flip-flop: FAIL step 3: pin Q expected 0, got 1"),
        "{stdout}"
    );
    assert!(
        stdout.contains("[Combinational plan] D flip-flop: FAIL step 3: pin Q expected 0, got 1"),
        "{stdout}"
    );
}

#[test]
fn test_vectors_runs_only_the_requested_kernel() {
    let output = run(&[
        "--test-vectors",
        fixture("dff-pass.dig").to_str().unwrap(),
        "--kernel",
        "changed-signals",
    ]);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout.trim(),
        "[Changed signals] D flip-flop: PASS (10 steps)"
    );
}

#[test]
fn test_vectors_rejects_a_missing_file_and_an_unknown_kernel() {
    let output = run(&["--test-vectors", "no-such-file.dig"]);
    assert_eq!(output.status.code(), Some(2));
    let output = run(&[
        "--test-vectors",
        fixture("dff-pass.dig").to_str().unwrap(),
        "--kernel",
        "nope",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("kernel must be"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_vectors_runs_assignments_while_loops_and_declared_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("scripted.dig");
    let fixture = std::fs::read_to_string(fixture("dff-pass.dig")).unwrap();
    let (before, rest) = fixture.split_once("<dataString>").unwrap();
    let (_, after) = rest.split_once("</dataString>").unwrap();
    let script = "D C Q Check\n\
        declare Check = ite(Q = 1, signExt(3, 7), 0);\n\
        let pulses = 0;\n\
        while (Q = 0)\n\
            let pulses = pulses + 1;\n\
            1 C 1 (-1)\n\
        end while\n\
        loop (i, 2)\n\
            let pulses = i;\n\
            (i) C (i) (-i)\n\
        end loop\n\
        (pulses) C 1 (-1)\n";
    std::fs::write(
        &file,
        format!("{before}<dataString>{script}</dataString>{after}"),
    )
    .unwrap();
    let output = run(&["--test-vectors", file.to_str().unwrap()]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        [
            "[Full scan] D flip-flop: PASS (4 steps)",
            "[Changed signals] D flip-flop: PASS (4 steps)",
            "[Combinational plan] D flip-flop: PASS (4 steps)",
        ]
    );
}
