use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};

fn project(label: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("espalier-cli-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn run(root: &PathBuf, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_espalier"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn fixture_schema_cli_round_trip_and_json_robot_output() {
    let root = project("fixture");
    run(&root, &["init", "--json"]);
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    fs::copy(
        fixtures.join("specs.jsonl"),
        root.join(".espalier/specs.jsonl"),
    )
    .unwrap();
    fs::copy(
        fixtures.join("plans.jsonl"),
        root.join(".espalier/plans.jsonl"),
    )
    .unwrap();
    fs::create_dir_all(root.join(".espalier/docs")).unwrap();
    for id in [
        "auth-refresh",
        "minimal-draft",
        "auth-refresh-v1",
        "standalone-draft",
    ] {
        fs::copy(
            fixtures.join(format!("{id}.md")),
            root.join(format!(".espalier/docs/{id}.md")),
        )
        .unwrap();
    }
    let listed = run(&root, &["spec", "list", "--status", "active", "--json"]);
    assert_eq!(listed["success"], true);
    assert_eq!(listed["command"], "spec list");
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["specs"][0]["createdAt"], "2026-01-03T10:00:00.000Z");
    let shown = run(&root, &["plan", "show", "auth-refresh-v1", "--robot"]);
    assert_eq!(run(&root, &["validate", "--json"])["valid"], true);
    assert_eq!(shown["success"], true);
    assert_eq!(shown["command"], "plan show");
    assert_eq!(shown["plan"]["steps"].as_array().unwrap().len(), 3);
    assert!(root.join(".espalier/index.db").exists());
    fs::write(root.join(".espalier/docs/orphan.md"), "# orphan\n").unwrap();
    assert_eq!(run(&root, &["validate", "--json"])["valid"], false);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn cli_spec_and_plan_lifecycle_and_index_rebuild() {
    let root = project("lifecycle");
    run(&root, &["init", "--json"]);
    let created_spec = run(
        &root,
        &[
            "spec",
            "create",
            "session-spec",
            "--title",
            "Session handling",
            "--objective",
            "Renew sessions safely",
            "--acceptance",
            "Expired tokens renew",
            "--json",
        ],
    );
    assert_eq!(created_spec["spec"]["status"], "draft");
    assert!(root.join(".espalier/specs.jsonl").exists());
    assert!(root.join(".espalier/docs/session-spec.md").exists());
    let updated_spec = run(
        &root,
        &[
            "spec",
            "update",
            "session-spec",
            "--objective",
            "Renew sessions without interruption",
            "--json",
        ],
    );
    assert_eq!(
        updated_spec["spec"]["objective"],
        "Renew sessions without interruption"
    );
    run(&root, &["spec", "start", "session-spec", "--json"]);
    let created_plan = run(
        &root,
        &[
            "plan",
            "create",
            "session-plan",
            "--title",
            "Implement renewal",
            "--spec",
            "session-spec",
            "--summary",
            "Build and verify renewal",
            "--step",
            "Implement token refresh",
            "--json",
        ],
    );
    assert_eq!(created_plan["plan"]["spec"], "session-spec");
    let updated_plan = run(
        &root,
        &[
            "plan",
            "update",
            "session-plan",
            "--summary",
            "Build, test, and verify renewal",
            "--json",
        ],
    );
    assert_eq!(
        updated_plan["plan"]["summary"],
        "Build, test, and verify renewal"
    );
    run(&root, &["plan", "start", "session-plan", "--json"]);
    run(
        &root,
        &[
            "plan",
            "block",
            "session-plan",
            "--reason",
            "Waiting on key rotation",
            "--robot",
        ],
    );
    let resumed = run(&root, &["plan", "resume", "session-plan", "--json"]);
    assert_eq!(resumed["plan"]["status"], "active");
    run(
        &root,
        &[
            "plan",
            "complete",
            "session-plan",
            "--summary",
            "Renewal shipped",
            "--json",
        ],
    );
    let listed = run(&root, &["plan", "list", "--status", "done", "--json"]);
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["plans"][0]["id"], "session-plan");
    let completed = run(
        &root,
        &[
            "spec",
            "complete",
            "session-spec",
            "--summary",
            "Session behavior delivered",
            "--json",
        ],
    );
    assert_eq!(completed["spec"]["status"], "done");
    assert!(root.join(".espalier/index.db").exists());
    fs::write(root.join(".espalier/docs/orphan.md"), "# orphan\n").unwrap();
    assert_eq!(run(&root, &["validate", "--json"])["valid"], false);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn toon_format_serializes_cli_envelope() {
    let root = project("toon");
    let output = Command::new(env!("CARGO_BIN_EXE_espalier"))
        .current_dir(&root)
        .args(["init", "--format", "toon"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("ok: true"), "{text}");
    assert!(text.contains("data:"), "{text}");
    assert!(text.contains("espalierDir:"), "{text}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn doctor_reports_store_and_completions_generate_shell_script() {
    let root = project("doctor-completions");
    let output = Command::new(env!("CARGO_BIN_EXE_espalier"))
        .current_dir(&root)
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let doctor: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(doctor["command"], "doctor");
    assert_eq!(doctor["storeRootExists"], false);

    let output = Command::new(env!("CARGO_BIN_EXE_espalier"))
        .current_dir(&root)
        .args(["completions", "bash"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let script = String::from_utf8(output.stdout).unwrap();
    assert!(script.contains("espalier"));
    assert!(script.contains("doctor"));
    assert!(script.contains("completions"));
    let _ = fs::remove_dir_all(root);
}
