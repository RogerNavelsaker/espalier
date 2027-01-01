use rhizome::{hash::Sha256Stream, verify::VerifyReport};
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
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["ok"], true);
    envelope["data"].clone()
}

#[test]
fn fixture_schema_cli_round_trip_and_json_robot_output() {
    let root = project("fixture");
    run(&root, &["init", "--format", "json"]);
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
    let listed = run(&root, &["spec", "list", "--status", "active", "--format", "json"]);
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["specs"][0]["createdAt"], "2026-01-03T10:00:00.000Z");
    let shown = run(&root, &["plan", "show", "auth-refresh-v1", "--robot"]);
    assert_eq!(run(&root, &["validate", "--format", "json"])["valid"], true);
    assert_eq!(shown["plan"]["steps"].as_array().unwrap().len(), 3);
    assert!(root.join(".espalier/index.db").exists());
    fs::write(root.join(".espalier/docs/orphan.md"), "# orphan\n").unwrap();
    assert_eq!(run(&root, &["validate", "--format", "json"])["valid"], false);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn cli_spec_and_plan_lifecycle_and_index_rebuild() {
    let root = project("lifecycle");
    run(&root, &["init", "--format", "json"]);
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
            "--format", "json",
        ],
    );
    assert_eq!(created_spec["spec"]["status"], "draft");
    assert!(root.join(".espalier/specs.jsonl").exists());
    assert!(root.join(".espalier/docs/specs/session-spec.md").exists());
    let updated_spec = run(
        &root,
        &[
            "spec",
            "update",
            "session-spec",
            "--objective",
            "Renew sessions without interruption",
            "--format", "json",
        ],
    );
    assert_eq!(
        updated_spec["spec"]["objective"],
        "Renew sessions without interruption"
    );
    run(&root, &["spec", "start", "session-spec", "--format", "json"]);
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
            "--format", "json",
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
            "--format", "json",
        ],
    );
    assert_eq!(
        updated_plan["plan"]["summary"],
        "Build, test, and verify renewal"
    );
    run(&root, &["plan", "start", "session-plan", "--format", "json"]);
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
    let resumed = run(&root, &["plan", "resume", "session-plan", "--format", "json"]);
    assert_eq!(resumed["plan"]["status"], "active");
    run(
        &root,
        &[
            "plan",
            "complete",
            "session-plan",
            "--summary",
            "Renewal shipped",
            "--format", "json",
        ],
    );
    let listed = run(&root, &["plan", "list", "--status", "done", "--format", "json"]);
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
            "--format", "json",
        ],
    );
    assert_eq!(completed["spec"]["status"], "done");
    assert!(root.join(".espalier/index.db").exists());
    fs::write(root.join(".espalier/docs/orphan.md"), "# orphan\n").unwrap();
    assert_eq!(run(&root, &["validate", "--format", "json"])["valid"], false);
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
        .args(["doctor", "--format", "json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let doctor: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(doctor["ok"], true);
    assert_eq!(doctor["data"]["storeRootExists"], false);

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

fn output(root: &PathBuf, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_espalier"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn security_transitions_and_event_audit() {
    let root = project("audit");
    run(&root, &["init", "--format", "json"]);
    for id in ["../escape", "", "bad/name", "bad..name", "bad.name"] {
        let result = output(&root, &["spec", "create", id, "--title", "X", "--format", "json"]);
        assert!(!result.status.success());
        let error: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(error["ok"], false);
    }
    assert!(
        !output(&root, &["spec", "block", "x", "--reason", "x"])
            .status
            .success()
    );
    assert!(
        !output(
            &root,
            &["spec", "create", "x", "--title", "x", "--step", "x"]
        )
        .status
        .success()
    );
    assert!(
        !output(
            &root,
            &[
                "plan", "create", "p", "--title", "P", "--spec", "missing", "--robot"
            ]
        )
        .status
        .success()
    );
    run(
        &root,
        &[
            "spec",
            "create",
            "same",
            "--title",
            "Spec",
            "--objective",
            "spec body",
            "--format", "json",
        ],
    );
    run(&root, &["spec", "start", "same", "--format", "json"]);
    run(
        &root,
        &[
            "plan",
            "create",
            "same",
            "--title",
            "Plan",
            "--spec",
            "same",
            "--summary",
            "plan body",
            "--format", "json",
        ],
    );
    assert_eq!(
        run(&root, &["spec", "list", "--format", "json"])["specs"][0]["objective"],
        "spec body"
    );
    assert_eq!(
        run(&root, &["plan", "list", "--format", "json"])["plans"][0]["summary"],
        "plan body"
    );
    assert!(
        !output(
            &root,
            &["spec", "complete", "same", "--summary", "done", "--format", "json"]
        )
        .status
        .success()
    );
    run(&root, &["plan", "start", "same", "--format", "json"]);
    run(
        &root,
        &["plan", "block", "same", "--reason", "waiting", "--format", "json"],
    );
    assert_eq!(
        run(&root, &["plan", "show", "same", "--format", "json"])["plan"]["blockReason"],
        "waiting"
    );
    assert_eq!(
        run(&root, &["audit", "--format", "json"])["blocked"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        !output(
            &root,
            &["plan", "update", "same", "--status", "done", "--format", "json"]
        )
        .status
        .success()
    );
    let plan = run(
        &root,
        &[
            "plan",
            "update",
            "same",
            "--status",
            "done",
            "--summary",
            "finished",
            "--format", "json",
        ],
    );
    assert!(plan["plan"]["completedAt"].is_string());
    run(
        &root,
        &[
            "spec",
            "complete",
            "same",
            "--summary",
            "finished",
            "--format", "json",
        ],
    );
    assert!(
        run(&root, &["event", "list", "--format", "json"])["count"]
            .as_u64()
            .unwrap()
            >= 6
    );
    assert!(
        fs::read_to_string(root.join(".espalier/.gitignore"))
            .unwrap()
            .contains("!events.jsonl")
    );
    assert!(root.join(".espalier/docs/specs/same.md").is_file());
    assert!(root.join(".espalier/docs/plans/same.md").is_file());
    let toon = output(&root, &["plan", "show", "missing", "--format", "toon"]);
    assert!(!toon.status.success());
    assert!(String::from_utf8_lossy(&toon.stdout).contains("ok: false"));
    let completion = output(&root, &["completions", "bash", "--format", "json"]);
    assert!(completion.status.success());
    assert!(
        !String::from_utf8_lossy(&completion.stdout)
            .trim_start()
            .starts_with('{')
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn legacy_markdown_and_blank_lines_remain_readable() {
    let root = project("legacy-body");
    run(&root, &["init", "--format", "json"]);
    run(
        &root,
        &["spec", "create", "legacy", "--title", "Title", "--format", "json"],
    );
    let metadata = root.join(".espalier/specs.jsonl");
    let text = fs::read_to_string(&metadata).unwrap();
    fs::write(&metadata, format!("\n{text}\n")).unwrap();
    fs::remove_file(root.join(".espalier/docs/specs/legacy.md")).unwrap();
    fs::write(
        root.join(".espalier/docs/legacy.md"),
        "# Other heading\nFirst line\n",
    )
    .unwrap();
    let shown = run(&root, &["spec", "show", "legacy", "--format", "json"]);
    assert_eq!(shown["spec"]["objective"], "# Other heading\nFirst line");
    assert_eq!(
        run(&root, &["spec", "list", "--format", "json"])["specs"][0]["objective"],
        "# Other heading\nFirst line"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn verify_gated_options_fail_closed_before_legacy_execution() {
    let root = project("verify-gated-preflight");
    run(&root, &["init", "--format", "json"]);
    run(
        &root,
        &[
            "spec",
            "create",
            "ticketed",
            "--title",
            "Ticketed",
            "--acceptance",
            "cmd: touch should-not-run",
            "--format",
            "json",
        ],
    );
    let metadata = root.join(".espalier/specs.jsonl");
    let mut ticket: Value = serde_json::from_str(
        fs::read_to_string(&metadata)
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    ticket["ticket"] = serde_json::json!({"schema": 2});
    fs::write(&metadata, format!("{ticket}\n")).unwrap();

    let rejected = output(&root, &["verify", "ticketed", "--format", "json"]);
    assert_eq!(rejected.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&rejected.stdout)
            .contains("ticket-bearing spec requires --spec-root")
    );
    assert!(!root.join("should-not-run").exists());

    let rejected = output(
        &root,
        &[
            "verify",
            "ticketed",
            "--policy-ref",
            "refs/remotes/origin/main",
            "--format",
            "json",
        ],
    );
    assert_eq!(rejected.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&rejected.stdout)
            .contains("--policy-ref cannot be used without --spec-root")
    );

    let rejected = output(
        &root,
        &[
            "verify",
            "ticketed",
            "--require-commit",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "--format",
            "json",
        ],
    );
    assert_eq!(rejected.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&rejected.stdout)
            .contains("gated verification requires --spec-root")
    );

    let rejected = output(
        &root,
        &["verify", "ticketed", "--timeout", "0", "--format", "json"],
    );
    assert_eq!(rejected.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("invalid timeout"));

    ticket["ticket"] = serde_json::json!("malformed");
    fs::write(&metadata, format!("{ticket}\n")).unwrap();
    let rejected = output(&root, &["verify", "ticketed", "--format", "json"]);
    assert_eq!(rejected.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("malformed target ticket metadata"));
    assert!(!root.join("should-not-run").exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn timeout_alone_stays_v1_ungated_and_stops_command() {
    let root = project("verify-timeout-v1");
    run(&root, &["init", "--format", "json"]);
    run(
        &root,
        &[
            "spec",
            "create",
            "s",
            "--title",
            "Timeout",
            "--acceptance",
            "cmd: sleep 3",
            "--format",
            "json",
        ],
    );
    let start = std::time::Instant::now();
    let report = run(
        &root,
        &["verify", "s", "--timeout", "1", "--format", "json"],
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(3));
    assert_eq!(report["status"], "fail");
    assert!(report["receipts"][0]["schema"].is_null());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn timeout_kills_descendants_in_command_process_group() {
    let root = project("verify-timeout-process-group");
    run(&root, &["init", "--format", "json"]);
    let marker = root.join("child-survived");
    let command = format!("cmd: sleep 2; echo alive > {}", marker.display());
    run(
        &root,
        &[
            "spec",
            "create",
            "s",
            "--title",
            "Timeout group",
            "--acceptance",
            &command,
            "--format",
            "json",
        ],
    );
    let start = std::time::Instant::now();
    let report = run(&root, &["verify", "s", "--timeout", "1", "--format", "json"]);
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(report["status"], "fail");
    std::thread::sleep(std::time::Duration::from_millis(1300));
    assert!(!marker.exists(), "timed-out descendant wrote its marker");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn trusted_policy_ticket_selects_v2_from_committed_policy_only() {
    fn commit(root: &PathBuf) -> String {
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .args(["add", "-A"])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "-qm",
                    "policy",
                ])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
        String::from_utf8(
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(root)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned()
    }

    let target = active_for_policy("v2-policy-target");
    fs::create_dir(target.join("src")).unwrap();
    fs::write(
        target.join("Cargo.toml"),
        "[package]\nname = \"gated-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(
        target.join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"gated-fixture\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        target.join("src/lib.rs"),
        "#[test]\nfn harmless_fixture() { assert_eq!(2 + 2, 4); }\n",
    )
    .unwrap();
    let _target_commit = commit(&target);
    let policy = project("v2-policy-root");
    run(&policy, &["init", "--format", "json"]);
    run(
        &policy,
        &[
            "spec",
            "create",
            "s",
            "--title",
            "Policy",
            "--acceptance",
            "cmd: true",
            "--format",
            "json",
        ],
    );
    let metadata = policy.join(".espalier/specs.jsonl");
    let mut ticket: Value = serde_json::from_str(
        fs::read_to_string(&metadata)
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    ticket["ticket"] = serde_json::json!({"schema": 2, "bind_commit": false, "cwd": ".", "allow": [["true"]]});
    ticket["acceptance"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!("cmd: true"));
    fs::write(&metadata, format!("{ticket}\n")).unwrap();
    let policy_commit = commit(&policy);
    assert!(
        Command::new("git")
            .args(["update-ref", "refs/remotes/origin/main", &policy_commit])
            .current_dir(&policy)
            .status()
            .unwrap()
            .success()
    );

    fs::write(target.join(".espalier/specs.jsonl"), "not valid json\n").unwrap();
    let _target_commit_with_malformed_metadata = commit(&target);
    fs::write(
        target.join(".espalier/receipts.jsonl"),
        concat!(
            "{\"kind\":\"spec\",\"id\":\"s\",\"command\":\"true\",\"exit_code\":0,\"timestamp\":\"old\",\"commit\":null,\"content_hash\":\"old\",\"status\":\"pass\"}\n",
            "{\"kind\":\"spec\",\"id\":\"s\",\"command\":\"older v2 command\",\"exit_code\":0,\"timestamp\":\"old\",\"commit\":null,\"content_hash\":\"old\",\"status\":\"pass\",\"schema\":2}\n"
        ),
    )
    .unwrap();

    let result = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--format",
            "json",
        ],
    );
    assert_eq!(
        result.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["data"]["status"], "pass");
    assert_eq!(report["data"]["receipts"][0]["schema"], 2);
    assert_eq!(report["data"]["receipts"][0]["allowed_by"][0], "true");
    let typed_report: VerifyReport = serde_json::from_value(report["data"].clone()).unwrap();
    assert_eq!(typed_report.status, "pass");
    assert_eq!(typed_report.receipts.len(), 1);
    let persisted_receipts: Vec<Value> = fs::read_to_string(target.join(".espalier/receipts.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(persisted_receipts.len(), 2);
    assert!(persisted_receipts.iter().any(|receipt| {
        receipt["command"] == "older v2 command" && receipt["schema"] == 2
    }));
    assert!(persisted_receipts.iter().any(|receipt| {
        receipt["command"] == "true" && receipt["schema"] == 2 && receipt["timestamp"] != "old"
    }));
    let before_cargo_rejection = fs::read_to_string(target.join(".espalier/receipts.jsonl")).unwrap();
    ticket["acceptance"] = serde_json::json!(["cmd: cargo test --locked"]);
    ticket["ticket"]["allow"] = serde_json::json!([["cargo", "test", "--locked"]]);
    fs::write(&metadata, format!("{ticket}\n")).unwrap();
    assert!(Command::new("git")
        .args(["add", "-A"])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "cargo preflight fixture"
        ])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let cargo_policy_commit = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&policy)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    assert!(Command::new("git")
        .args(["update-ref", "refs/remotes/origin/main", &cargo_policy_commit])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let missing_vendor = output(&target, &[
        "verify", "s", "--spec-root", policy.to_str().unwrap(), "--policy-ref",
        "refs/remotes/origin/main", "--format", "json",
    ]);
    assert_eq!(missing_vendor.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing_vendor.stdout).contains("requires --cargo-vendor-dir"));
    assert_eq!(fs::read_to_string(target.join(".espalier/receipts.jsonl")).unwrap(), before_cargo_rejection);
    let vendor = project("policy-vendor-dir");
    let cargo_pass = output(&target, &[
        "verify", "s", "--spec-root", policy.to_str().unwrap(), "--policy-ref",
        "refs/remotes/origin/main", "--cargo-vendor-dir", vendor.to_str().unwrap(), "--format", "json",
    ]);
    assert_eq!(cargo_pass.status.code(), Some(0), "{}", String::from_utf8_lossy(&cargo_pass.stdout));
    let cargo_report: Value = serde_json::from_slice(&cargo_pass.stdout).unwrap();
    assert_eq!(cargo_report["data"]["status"], "pass");
    assert_eq!(cargo_report["data"]["receipts"][0]["command"], "cargo test --locked");
    assert_eq!(cargo_report["data"]["receipts"][0]["schema"], 2);
    let before_not_run = fs::read_to_string(target.join(".espalier/receipts.jsonl")).unwrap();
    ticket["acceptance"] = serde_json::json!([]);
    fs::write(&metadata, format!("{ticket}\n")).unwrap();
    assert!(Command::new("git")
        .args(["add", "-A"])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "not run fixture"
        ])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let empty_policy_commit = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&policy)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    assert!(Command::new("git")
        .args(["update-ref", "refs/remotes/origin/main", &empty_policy_commit])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let not_run = output(&target, &[
        "verify", "s", "--spec-root", policy.to_str().unwrap(), "--policy-ref",
        "refs/remotes/origin/main", "--format", "json",
    ]);
    assert_eq!(not_run.status.code(), Some(4));
    assert_eq!(fs::read_to_string(target.join(".espalier/receipts.jsonl")).unwrap(), before_not_run);
    ticket["acceptance"] = serde_json::json!(["cmd: false"]);
    ticket["ticket"]["allow"] = serde_json::json!([["false"]]);
    fs::write(&metadata, format!("{ticket}\n")).unwrap();
    assert!(Command::new("git")
        .args(["add", "-A"])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "failure fixture"
        ])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let failed_policy_commit = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&policy)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    assert!(Command::new("git")
        .args(["update-ref", "refs/remotes/origin/main", &failed_policy_commit])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let failed = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--format",
            "json",
        ],
    );
    assert_eq!(
        failed.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&failed.stdout)
    );
    let failed_report: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(failed_report["error"]["code"], "command_failed");
    assert!(failed_report["data"].is_null());
    let final_receipts: Vec<Value> = fs::read_to_string(target.join(".espalier/receipts.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(final_receipts.iter().filter(|receipt| receipt["command"] == "false").count(), 1);
    let before_rejected = fs::read_to_string(target.join(".espalier/receipts.jsonl")).unwrap();
    let rejected = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--require-commit",
            "0000000000000000000000000000000000000000",
            "--format",
            "json",
        ],
    );
    assert_eq!(rejected.status.code(), Some(4));
    assert_eq!(
        fs::read_to_string(target.join(".espalier/receipts.jsonl")).unwrap(),
        before_rejected
    );

    let overlapping_vendor = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--cargo-vendor-dir",
            target.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert_eq!(overlapping_vendor.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&overlapping_vendor.stdout).contains("must be disjoint"));

    let short_ref = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "origin/main",
            "--format",
            "json",
        ],
    );
    assert_eq!(short_ref.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&short_ref.stdout).contains("full refs/remotes/ ref"));

    let untracked = policy.join("untracked-policy-fixture");
    fs::write(&untracked, "inert fixture\n").unwrap();
    let dirty = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--format",
            "json",
        ],
    );
    assert_eq!(dirty.status.code(), Some(4));
    assert!(
        String::from_utf8_lossy(&dirty.stdout).contains("trusted policy checkout is not clean")
    );
    fs::remove_file(untracked).unwrap();

    let git_config = policy.join(".git/config");
    let original_config = fs::read_to_string(&git_config).unwrap();
    fs::write(
        &git_config,
        format!("{original_config}\n[core]\nalternateRefsCommand = echo unsafe\n"),
    )
    .unwrap();
    let poisoned = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--format",
            "json",
        ],
    );
    assert_eq!(poisoned.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&poisoned.stdout).contains("unsafe git config"));
    fs::write(&git_config, original_config).unwrap();
    let _ = fs::remove_dir_all(target);
    let _ = fs::remove_dir_all(policy);
    let _ = fs::remove_dir_all(vendor);
}

#[test]
fn trusted_policy_preflight_binds_commit_and_rejects_bad_roots_or_refs() {
    fn commit(root: &PathBuf, message: &str) -> String {
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .args(["add", "-A"])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "-qm",
                    message,
                ])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
        String::from_utf8(
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(root)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned()
    }

    let target = active_for_policy("policy-target");
    let target_commit = commit(&target, "target policy test");
    let policy = project("policy-root");
    run(&policy, &["init", "--format", "json"]);
    run(
        &policy,
        &[
            "spec",
            "create",
            "s",
            "--title",
            "Policy",
            "--acceptance",
            "cmd: true",
            "--format",
            "json",
        ],
    );
    let policy_metadata = policy.join(".espalier/specs.jsonl");
    let mut policy_record: Value = serde_json::from_str(
        fs::read_to_string(&policy_metadata).unwrap().lines().next().unwrap(),
    )
    .unwrap();
    policy_record["acceptance"] = serde_json::json!([]);
    fs::write(&policy_metadata, format!("{policy_record}\n")).unwrap();
    let policy_commit = commit(&policy, "trusted policy");
    assert!(
        Command::new("git")
            .args(["update-ref", "refs/remotes/origin/main", &policy_commit])
            .current_dir(&policy)
            .status()
            .unwrap()
            .success()
    );

    assert!(!target.join(".espalier/receipts.jsonl").exists());
    let not_run = output(&target, &[
        "verify", "s", "--spec-root", policy.to_str().unwrap(), "--policy-ref",
        "refs/remotes/origin/main", "--require-commit", &target_commit, "--format", "json",
    ]);
    assert_eq!(not_run.status.code(), Some(4));
    let not_run_report: Value = serde_json::from_slice(&not_run.stdout).unwrap();
    assert_eq!(not_run_report["error"]["code"], "conflict");
    assert!(!target.join(".espalier/receipts.jsonl").exists());

    let nested_cli_command = format!(
        "cmd: \"{}\" verify s --format json",
        env!("CARGO_BIN_EXE_espalier")
    );
    policy_record["acceptance"] = serde_json::json!([
        "cmd: true",
        "cmd: head -c 262144 /dev/zero; head -c 262144 /dev/zero >&2",
        "cmd: test ! -t 0",
        "cmd: (sleep 1; touch gated-child-survived) &",
        nested_cli_command
    ]);
    fs::write(&policy_metadata, format!("{policy_record}\n")).unwrap();
    assert!(Command::new("git").args(["add", "-A"]).current_dir(&policy).status().unwrap().success());
    assert!(Command::new("git").args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "commands fixture"]).current_dir(&policy).status().unwrap().success());
    let policy_commit = String::from_utf8(Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&policy).output().unwrap().stdout).unwrap().trim().to_owned();
    assert!(Command::new("git").args(["update-ref", "refs/remotes/origin/main", &policy_commit]).current_dir(&policy).status().unwrap().success());

    let verified = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--require-commit",
            &target_commit,
            "--format",
            "json",
        ],
    );
    assert_eq!(
        verified.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&verified.stdout)
    );
    let report: Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(report["data"]["status"], "pass");
    assert_eq!(report["data"]["receipts"].as_array().unwrap().len(), 5);
    assert!(report["data"]["receipts"].as_array().unwrap().iter().all(|receipt| receipt["schema"] == 2 && receipt["policy_commit"] == policy_commit));
    let output_receipt = report["data"]["receipts"].as_array().unwrap().iter().find(|receipt| receipt["command"].as_str().unwrap().starts_with("head -c")).unwrap();
    assert_eq!(output_receipt["stdout_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(output_receipt["stderr_sha256"].as_str().unwrap().len(), 64);
    let mut expected_digest = Sha256Stream::new();
    expected_digest.update(&vec![0u8; 262_144]);
    let expected_digest = expected_digest.finish();
    assert_eq!(output_receipt["stdout_sha256"], expected_digest);
    assert_eq!(output_receipt["stderr_sha256"], expected_digest);
    let stdin_receipt = report["data"]["receipts"].as_array().unwrap().iter().find(|receipt| receipt["command"] == "test ! -t 0").unwrap();
    assert_eq!(stdin_receipt["status"], "pass");
    let typed_report: VerifyReport = serde_json::from_value(report["data"].clone()).unwrap();
    assert_eq!(typed_report.status, "pass");
    assert_eq!(typed_report.receipts.len(), 5);
    std::thread::sleep(std::time::Duration::from_millis(1200));
    assert!(!target.join("gated-child-survived").exists());

    let allowed_dirty_file = target.join("allowed-dirty-fixture");
    fs::write(&allowed_dirty_file, "inert allowed-dirty fixture\n").unwrap();
    let allowed_dirty = output(&target, &[
        "verify", "s", "--spec-root", policy.to_str().unwrap(), "--policy-ref",
        "refs/remotes/origin/main", "--require-commit", &target_commit, "--allow-dirty", "--format", "json",
    ]);
    assert_eq!(allowed_dirty.status.code(), Some(0), "{}", String::from_utf8_lossy(&allowed_dirty.stdout));
    let allowed_dirty_report: Value = serde_json::from_slice(&allowed_dirty.stdout).unwrap();
    assert_eq!(allowed_dirty_report["data"]["status"], "pass");
    assert!(allowed_dirty_report["data"]["receipts"].as_array().unwrap().iter().all(|receipt| receipt["working_tree_clean"] == false));
    fs::remove_file(allowed_dirty_file).unwrap();

    policy_record["acceptance"] = serde_json::json!([
        "cmd: sleep 10; true",
        "cmd: sleep 10; false"
    ]);
    fs::write(&policy_metadata, format!("{policy_record}\n")).unwrap();
    assert!(Command::new("git")
        .args(["add", "-A"])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "timeout fixture"
        ])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let timeout_policy_commit = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&policy)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    assert!(Command::new("git")
        .args(["update-ref", "refs/remotes/origin/main", &timeout_policy_commit])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let timed_out = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--require-commit",
            &target_commit,
            "--timeout",
            "1",
            "--format",
            "json",
        ],
    );
    assert_eq!(
        timed_out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&timed_out.stdout)
    );
    let timeout_report: Value = serde_json::from_slice(&timed_out.stdout).unwrap();
    assert_eq!(timeout_report["error"]["code"], "command_failed");
    assert!(timeout_report["data"].is_null());
    let timeout_receipts: Vec<Value> = fs::read_to_string(target.join(".espalier/receipts.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let timed_out_receipts: Vec<&Value> = timeout_receipts
        .iter()
        .filter(|receipt| receipt["command"].as_str().unwrap().starts_with("sleep 10;"))
        .collect();
    assert_eq!(timed_out_receipts.len(), 2);
    assert!(timed_out_receipts.iter().all(|receipt| {
        receipt["status"] == "fail" && receipt["exit_code"].is_null()
    }));

    let dirty_marker = target.join("gated-dirty-marker");
    fs::write(&dirty_marker, "inert dirty fixture\n").unwrap();
    let before_dirty = fs::read_to_string(target.join(".espalier/receipts.jsonl")).unwrap();
    let dirty_target = output(&target, &[
        "verify", "s", "--spec-root", policy.to_str().unwrap(), "--policy-ref",
        "refs/remotes/origin/main", "--require-commit", &target_commit, "--format", "json",
    ]);
    assert_eq!(dirty_target.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&dirty_target.stdout).contains("target worktree is not clean"));
    assert_eq!(fs::read_to_string(target.join(".espalier/receipts.jsonl")).unwrap(), before_dirty);
    fs::remove_file(dirty_marker).unwrap();

    policy_record["acceptance"] = serde_json::json!(["cmd: touch gated-created"]);
    fs::write(&policy_metadata, format!("{policy_record}\n")).unwrap();
    assert!(Command::new("git")
        .args(["add", "-A"])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "stale fixture"
        ])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let stale_policy_commit = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&policy)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    assert!(Command::new("git")
        .args(["update-ref", "refs/remotes/origin/main", &stale_policy_commit])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let stale = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--require-commit",
            &target_commit,
            "--format",
            "json",
        ],
    );
    assert_eq!(
        stale.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&stale.stdout)
    );
    let stale_report: Value = serde_json::from_slice(&stale.stdout).unwrap();
    assert_eq!(stale_report["error"]["code"], "conflict");
    assert!(stale_report["data"].is_null());
    let stale_receipts: Vec<Value> = fs::read_to_string(target.join(".espalier/receipts.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(stale_receipts.iter().any(|receipt| {
        receipt["command"] == "touch gated-created" && receipt["status"] == "stale"
    }));
    assert!(target.join("gated-created").exists());
    fs::remove_file(target.join("gated-created")).unwrap();

    let policy_dirty_marker = policy.join("post-command-dirty");
    policy_record["acceptance"] = serde_json::json!([format!(
        "cmd: touch '{}'",
        policy_dirty_marker.display()
    )]);
    fs::write(&policy_metadata, format!("{policy_record}\n")).unwrap();
    assert!(Command::new("git")
        .args(["add", "-A"])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "policy dirtiness fixture"
        ])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let policy_dirty_commit = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&policy)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    assert!(Command::new("git")
        .args(["update-ref", "refs/remotes/origin/main", &policy_dirty_commit])
        .current_dir(&policy)
        .status()
        .unwrap()
        .success());
    let dirty_policy_result = output(&target, &[
        "verify", "s", "--spec-root", policy.to_str().unwrap(), "--policy-ref",
        "refs/remotes/origin/main", "--require-commit", &target_commit, "--format", "json",
    ]);
    assert_eq!(dirty_policy_result.status.code(), Some(4));
    assert_eq!(serde_json::from_slice::<Value>(&dirty_policy_result.stdout).unwrap()["error"]["code"], "conflict");
    let dirty_policy_receipts: Vec<Value> = fs::read_to_string(target.join(".espalier/receipts.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(dirty_policy_receipts.iter().any(|receipt| {
        receipt["command"].as_str().unwrap().contains("post-command-dirty")
            && receipt["status"] == "stale"
    }));
    fs::remove_file(policy_dirty_marker).unwrap();

    let missing_commit = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--format",
            "json",
        ],
    );
    assert_eq!(missing_commit.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&missing_commit.stdout).contains("requires --require-commit"));

    let missing_policy_id = output(
        &target,
        &[
            "verify",
            "missing",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--require-commit",
            &target_commit,
            "--format",
            "json",
        ],
    );
    assert_eq!(missing_policy_id.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&missing_policy_id.stdout).contains("not found in policy commit")
    );

    let mismatch = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--require-commit",
            &"0".repeat(40),
            "--format",
            "json",
        ],
    );
    assert_eq!(mismatch.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&mismatch.stdout).contains("does not match --require-commit"));

    let uppercase = policy_commit.to_ascii_uppercase();
    if uppercase != policy_commit {
        let invalid_case = output(
            &target,
            &[
                "verify",
                "s",
                "--spec-root",
                policy.to_str().unwrap(),
                "--policy-ref",
                &uppercase,
                "--require-commit",
                &target_commit,
                "--format",
                "json",
            ],
        );
        assert_eq!(invalid_case.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&invalid_case.stdout).contains("lowercase hexadecimal"));
    }

    let same_root = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            target.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--require-commit",
            &target_commit,
            "--format",
            "json",
        ],
    );
    assert_eq!(same_root.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&same_root.stdout).contains("separate, non-nested repositories")
    );

    let topic_file = policy.join("topic.txt");
    fs::write(topic_file, "unmerged policy\n").unwrap();
    let topic_commit = commit(&policy, "untrusted topic");
    assert!(
        Command::new("git")
            .args(["update-ref", "refs/remotes/origin/topic", &topic_commit])
            .current_dir(&policy)
            .status()
            .unwrap()
            .success()
    );
    let unmerged = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/topic",
            "--require-commit",
            &target_commit,
            "--format",
            "json",
        ],
    );
    assert_eq!(unmerged.status.code(), Some(4));
    assert!(
        String::from_utf8_lossy(&unmerged.stdout)
            .contains("not reachable from a trusted remote mainline ref")
    );

    let stale_checkout = output(
        &target,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--require-commit",
            &target_commit,
            "--format",
            "json",
        ],
    );
    assert_eq!(stale_checkout.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&stale_checkout.stdout).contains("spec-root HEAD !="));

    let linked = project("policy-linked-target");
    assert!(
        Command::new("git")
            .args([
                "worktree",
                "add",
                "--detach",
                linked.to_str().unwrap(),
                &policy_commit
            ])
            .current_dir(&policy)
            .status()
            .unwrap()
            .success()
    );
    let shared_git_dir = output(
        &linked,
        &[
            "verify",
            "s",
            "--spec-root",
            policy.to_str().unwrap(),
            "--policy-ref",
            "refs/remotes/origin/main",
            "--format",
            "json",
        ],
    );
    assert_eq!(shared_git_dir.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&shared_git_dir.stdout).contains("distinct git common directories")
    );
    assert!(
        Command::new("git")
            .args(["worktree", "remove", "--force", linked.to_str().unwrap()])
            .current_dir(&policy)
            .status()
            .unwrap()
            .success()
    );

    let _ = fs::remove_dir_all(linked);
    let _ = fs::remove_dir_all(target);
    let _ = fs::remove_dir_all(policy);
}

fn active_for_policy(label: &str) -> PathBuf {
    let root = project(label);
    run(&root, &["init", "--format", "json"]);
    run(
        &root,
        &[
            "spec",
            "create",
            "s",
            "--title",
            "Target",
            "--acceptance",
            "cmd: true",
            "--format",
            "json",
        ],
    );
    run(&root, &["spec", "start", "s", "--format", "json"]);
    root
}

#[test]
fn verification_uses_shared_report_and_preserves_schema_two_receipts() {
    let root = project("receipt-compat");
    run(&root, &["init", "--format", "json"]);
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    fs::copy(
        fixtures.join("specs.jsonl"),
        root.join(".espalier/specs.jsonl"),
    )
    .unwrap();
    fs::copy(
        fixtures.join("auth-refresh.md"),
        root.join(".espalier/docs/specs/auth-refresh.md"),
    )
    .unwrap();
    let metadata = root.join(".espalier/specs.jsonl");
    let spec_text = fs::read_to_string(&metadata).unwrap();
    let mut spec: Value = serde_json::from_str(spec_text.lines().next().unwrap()).unwrap();
    spec["acceptance"] = serde_json::json!(["cmd: true"]);
    fs::write(&metadata, format!("{}\n", spec)).unwrap();

    let receipt_path = root.join(".espalier/receipts.jsonl");
    let v2_receipt = serde_json::json!({
        "kind": "spec", "id": "auth-refresh", "command": "cmd: true", "exit_code": 0,
        "timestamp": "2026-01-02T03:04:05Z", "commit": null, "content_hash": "old", "status": "pass",
        "schema": 2, "cwd": "tests", "stdout_sha256": "abc", "stderr_sha256": null,
        "allowed_by": ["test"], "working_tree_clean": true, "policy_commit": "policy"
    });
    let unrelated = serde_json::json!({
        "kind": "plan", "id": "elsewhere", "command": "cmd: keep", "exit_code": 0,
        "timestamp": "2026-01-02T03:04:05Z", "commit": null, "content_hash": "unrelated", "status": "pass"
    });
    let matching_v1_receipt = serde_json::json!({
        "kind": "spec", "id": "auth-refresh", "command": "cmd: true", "exit_code": 0,
        "timestamp": "2026-01-02T03:04:05Z", "commit": null, "content_hash": "old", "status": "pass"
    });
    fs::write(
        &receipt_path,
        format!("{}\n{}\n{}\n", v2_receipt, matching_v1_receipt, unrelated),
    )
    .unwrap();

    let report_json = run(&root, &["verify", "auth-refresh", "--format", "json"]);
    let report: VerifyReport = serde_json::from_value(report_json.clone()).unwrap();
    assert_eq!(report.id, "auth-refresh");
    assert_eq!(report.status, "pass");
    assert_eq!(report.receipts.len(), 1);
    assert_eq!(report.receipts[0].schema, 1);
    let serialized = serde_json::to_string(&report).unwrap();
    let decoded: VerifyReport = serde_json::from_str(&serialized).unwrap();
    let round_trip = serde_json::to_value(decoded).unwrap();
    assert_eq!(round_trip, report_json);
    assert!(report_json["receipts"][0].get("schema").is_none());
    let lines = fs::read_to_string(&receipt_path).unwrap();
    let stored: Vec<Value> = lines
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let preserved = stored.iter().find(|r| r["schema"] == 2).unwrap();
    assert_eq!(preserved["cwd"], "tests");
    assert_eq!(preserved["stdout_sha256"], "abc");
    assert_eq!(preserved["allowed_by"], serde_json::json!(["test"]));
    assert_eq!(preserved["policy_commit"], "policy");
    assert!(stored.iter().any(|r| r["id"] == "elsewhere"));
    assert_eq!(
        stored
            .iter()
            .filter(|r| r["kind"] == "spec" && r["id"] == "auth-refresh")
            .count(),
        2
    );
    assert!(
        stored
            .iter()
            .any(|r| r["id"] == "auth-refresh" && r["schema"] == 2)
    );
    assert!(
        stored
            .iter()
            .any(|r| r["id"] == "auth-refresh" && r.get("schema").is_none())
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn verification_receipts_guard_completion_and_detect_content_changes() {
    let root = project("receipts");
    run(&root, &["init", "--format", "json"]);
    fs::write(root.join("source.txt"), "first").unwrap();
    run(
        &root,
        &[
            "spec",
            "create",
            "s",
            "--title",
            "Test",
            "--acceptance",
            "cmd: test -f source.txt",
            "--format", "json",
        ],
    );
    run(&root, &["spec", "start", "s", "--format", "json"]);
    assert!(
        !output(
            &root,
            &["spec", "complete", "s", "--summary", "done", "--format", "json"]
        )
        .status
        .success()
    );
    let verified = run(&root, &["verify", "s", "--format", "json"]);
    assert_eq!(verified["status"], "pass");
    assert_eq!(verified["receipts"][0]["exit_code"], 0);
    assert!(verified["receipts"][0]["timestamp"].is_string());
    fs::write(root.join("source.txt"), "changed").unwrap();
    let stale = output(
        &root,
        &["spec", "complete", "s", "--summary", "done", "--format", "json"],
    );
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stdout).contains("stale"));
    run(&root, &["verify", "s", "--format", "json"]);
    run(
        &root,
        &["spec", "complete", "s", "--summary", "done", "--format", "json"],
    );

    run(
        &root,
        &[
            "spec",
            "create",
            "bad",
            "--title",
            "Bad",
            "--acceptance",
            "cmd: exit 7",
            "--format", "json",
        ],
    );
    run(&root, &["spec", "start", "bad", "--format", "json"]);
    let failed = run(&root, &["verify", "bad", "--format", "json"]);
    assert_eq!(failed["status"], "fail");
    assert_eq!(failed["receipts"][0]["exit_code"], 7);
    assert!(
        !output(
            &root,
            &[
                "spec",
                "update",
                "bad",
                "--status",
                "done",
                "--summary",
                "bypass",
                "--format", "json"
            ]
        )
        .status
        .success()
    );
    assert!(
        !output(
            &root,
            &["spec", "complete", "bad", "--summary", "done", "--format", "json"]
        )
        .status
        .success()
    );
    run(
        &root,
        &[
            "spec",
            "complete",
            "bad",
            "--summary",
            "done",
            "--force",
            "--format", "json",
        ],
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn linked_plan_verification_and_force() {
    let root = project("plan-receipts");
    run(&root, &["init", "--format", "json"]);
    run(
        &root,
        &[
            "spec",
            "create",
            "s",
            "--title",
            "Spec",
            "--acceptance",
            "cmd: false",
            "--format", "json",
        ],
    );
    run(
        &root,
        &[
            "plan", "create", "p", "--title", "Plan", "--spec", "s", "--format", "json",
        ],
    );
    run(&root, &["plan", "start", "p", "--format", "json"]);
    assert_eq!(run(&root, &["verify", "p", "--format", "json"])["status"], "fail");
    assert!(
        !output(
            &root,
            &["plan", "complete", "p", "--summary", "done", "--format", "json"]
        )
        .status
        .success()
    );
    run(
        &root,
        &[
            "plan",
            "complete",
            "p",
            "--summary",
            "done",
            "--force",
            "--format", "json",
        ],
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn attachments_validate_seeds_and_embed_context_in_dispatch() {
    let root = project("binder");
    run(&root, &["init", "--format", "json"]);
    run(
        &root,
        &[
            "spec",
            "create",
            "s",
            "--title",
            "Spec",
            "--objective",
            "Goal text",
            "--constraint",
            "Do not break data",
            "--acceptance",
            "cmd: true",
            "--format", "json",
        ],
    );
    run(
        &root,
        &[
            "plan",
            "create",
            "p",
            "--title",
            "Plan",
            "--spec",
            "s",
            "--step",
            "First step",
            "--format", "json",
        ],
    );
    fs::create_dir_all(root.join(".seeds")).unwrap();
    fs::write(root.join(".seeds/issues.jsonl"), "{\"id\":\"sd-1\"}\n").unwrap();
    fs::create_dir_all(root.join(".mulch/expertise")).unwrap();
    fs::write(
        root.join(".mulch/expertise/dev.jsonl"),
        "{\"id\":\"mx-1\",\"content\":\"Local knowledge\"}\n",
    )
    .unwrap();
    fs::create_dir_all(root.join(".scion")).unwrap();
    fs::write(
        root.join(".scion/handoffs.jsonl"),
        "{\"id\":\"task-1\",\"summary\":\"Handoff context\"}\n",
    )
    .unwrap();
    for (id, target, role) in [
        ("p", "seeds:sd-1", "tracks"),
        ("s", "mulch:mx-1", "informs"),
        ("p", "scion:task-1", "handoff"),
        ("p", "gh_pr:owner/repo#1", "delivers"),
    ] {
        run(&root, &["attach", id, target, "--role", role, "--format", "json"]);
    }
    assert!(
        !output(
            &root,
            &["attach", "p", "unknown:1", "--role", "tracks", "--format", "json"]
        )
        .status
        .success()
    );
    assert_eq!(
        run(&root, &["validate", "--check-seeds", "--format", "json"])["valid"],
        true
    );
    let brief = run(&root, &["dispatch", "p", "--embed-context", "--format", "json"])["brief"]
        .as_str()
        .unwrap()
        .to_owned();
    for text in [
        "# Goal",
        "# Steps",
        "# Machine-Checkable Acceptance",
        "# Red Lines",
        "First step",
        "cmd: true",
        "Local knowledge",
        "Handoff context",
    ] {
        assert!(brief.contains(text), "missing {text}: {brief}");
    }
    run(
        &root,
        &["attach", "p", "seeds:missing", "--role", "tracks", "--format", "json"],
    );
    assert_eq!(
        run(&root, &["validate", "--check-seeds", "--format", "json"])["valid"],
        false
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn verification_marks_commands_that_modify_content_stale() {
    let root = project("mutating-command");
    run(&root, &["init", "--format", "json"]);
    fs::write(root.join("source"), "before").unwrap();
    run(
        &root,
        &[
            "spec",
            "create",
            "s",
            "--title",
            "Mutator",
            "--acceptance",
            "cmd: echo after > source",
            "--format", "json",
        ],
    );
    run(&root, &["spec", "start", "s", "--format", "json"]);
    let receipt = run(&root, &["verify", "s", "--format", "json"]);
    assert_eq!(receipt["status"], "stale");
    fs::write(root.join("source"), "before").unwrap();
    let result = output(
        &root,
        &["spec", "complete", "s", "--summary", "done", "--format", "json"],
    );
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("stale"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn schema_two_guards_completion_and_force_preserves_v1_behavior() {
    fn active_spec(label: &str, acceptance: Option<&str>) -> PathBuf {
        let root = project(label);
        run(&root, &["init", "--format", "json"]);
        let mut args = vec!["spec", "create", "s", "--title", "Schema guard"];
        if let Some(command) = acceptance {
            args.extend(["--acceptance", command]);
        }
        args.extend(["--format", "json"]);
        run(&root, &args);
        run(&root, &["spec", "start", "s", "--format", "json"]);
        root
    }

    fn v2_receipt(command: &str) -> Value {
        serde_json::json!({
            "kind": "spec", "id": "s", "command": command, "exit_code": 0,
            "timestamp": "2026-01-02T03:04:05Z", "commit": null,
            "content_hash": "legacy-hash", "status": "pass", "schema": 2,
            "cwd": ".", "working_tree_clean": true
        })
    }

    fn write_receipts(root: &PathBuf, receipts: &[Value]) {
        let data = receipts
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(root.join(".espalier/receipts.jsonl"), format!("{data}\n")).unwrap();
    }

    let mixed = active_spec("schema-two-mixed", Some("cmd: true"));
    run(&mixed, &["verify", "s", "--format", "json"]);
    let receipt_path = mixed.join(".espalier/receipts.jsonl");
    let mut receipts: Vec<Value> = fs::read_to_string(&receipt_path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(receipts.iter().any(|r| r["schema"].is_null()));
    receipts.push(v2_receipt("cmd: true"));
    write_receipts(&mixed, &receipts);
    let rejected = output(
        &mixed,
        &["spec", "complete", "s", "--summary", "done", "--format", "json"],
    );
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("gated tasks require"));

    let v2_only = active_spec("schema-two-only", None);
    write_receipts(&v2_only, &[v2_receipt("cmd: historical")]);
    let rejected = output(
        &v2_only,
        &["spec", "complete", "s", "--summary", "done", "--format", "json"],
    );
    assert_eq!(rejected.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("gated tasks require"));
    run(
        &v2_only,
        &["spec", "complete", "s", "--summary", "done", "--force", "--format", "json"],
    );

    let v2_ticket = active_spec("schema-two-ticket", None);
    let metadata = v2_ticket.join(".espalier/specs.jsonl");
    let mut ticket: Value = serde_json::from_str(
        fs::read_to_string(&metadata).unwrap().lines().next().unwrap(),
    )
    .unwrap();
    ticket["ticket"] = serde_json::json!({"schema": 2});
    fs::write(&metadata, format!("{ticket}\n")).unwrap();
    let rejected = output(
        &v2_ticket,
        &["spec", "complete", "s", "--summary", "done", "--format", "json"],
    );
    assert_eq!(rejected.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("gated tasks require"));
    run(
        &v2_ticket,
        &["spec", "complete", "s", "--summary", "done", "--force", "--format", "json"],
    );

    let top_level_schema = active_spec("top-level-schema", None);
    let metadata = top_level_schema.join(".espalier/specs.jsonl");
    let mut ticket: Value = serde_json::from_str(
        fs::read_to_string(&metadata).unwrap().lines().next().unwrap(),
    )
    .unwrap();
    ticket["schema"] = serde_json::json!(2);
    fs::write(&metadata, format!("{ticket}\n")).unwrap();
    assert_eq!(
        run(
            &top_level_schema,
            &["spec", "complete", "s", "--summary", "done", "--format", "json"]
        )["spec"]["status"],
        "done"
    );

    let forced = active_spec("schema-two-force", None);
    write_receipts(&forced, &[v2_receipt("cmd: historical")]);
    run(
        &forced,
        &["spec", "complete", "s", "--summary", "done", "--force", "--format", "json"],
    );

    let legacy = active_spec("schema-one-pass", Some("cmd: true"));
    run(&legacy, &["verify", "s", "--format", "json"]);
    assert_eq!(
        run(
            &legacy,
            &["spec", "complete", "s", "--summary", "done", "--format", "json"]
        )["spec"]["status"],
        "done"
    );

    for root in [
        &mixed,
        &v2_only,
        &v2_ticket,
        &top_level_schema,
        &forced,
        &legacy,
    ] {
        let _ = fs::remove_dir_all(root);
    }
}

#[test]
fn receipts_bind_git_commit_and_migrate_existing_ignore_file() {
    let root = project("git-receipt");
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    run(&root, &["init", "--format", "json"]);
    fs::write(
        root.join(".espalier/.gitignore"),
        "*\n!specs.jsonl\n!plans.jsonl\n!docs/\n!docs/**\n",
    )
    .unwrap();
    fs::write(root.join("source"), "content").unwrap();
    assert!(
        Command::new("git")
            .args(["add", "source"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-qm",
                "initial"
            ])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    run(
        &root,
        &[
            "spec",
            "create",
            "s",
            "--title",
            "Git spec",
            "--acceptance",
            "cmd: true",
            "--format", "json",
        ],
    );
    run(&root, &["spec", "start", "s", "--format", "json"]);
    let receipt = run(&root, &["verify", "s", "--format", "json"]);
    assert!(
        receipt["receipts"][0]["commit"]
            .as_str()
            .is_some_and(|s| s.len() == 40)
    );
    run(
        &root,
        &["attach", "s", "seeds:sd-1", "--role", "tracks", "--format", "json"],
    );
    let ignore = fs::read_to_string(root.join(".espalier/.gitignore")).unwrap();
    assert!(ignore.lines().any(|line| line == "!receipts.jsonl"));
    assert!(ignore.lines().any(|line| line == "!attachments.jsonl"));
    assert!(
        Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "-qm",
                "next"
            ])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    let result = output(
        &root,
        &["spec", "complete", "s", "--summary", "done", "--format", "json"],
    );
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("stale"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn envelope_exit_codes_and_quiet() {
    let root = project("envelope-exit-quiet");
    run(&root, &["init", "--format", "json"]);

    // Missing spec -> ExitCode::NotFound (3) and error.code == "not_found"
    let not_found = output(&root, &["spec", "show", "missing-id", "--format", "json"]);
    assert_eq!(not_found.status.code(), Some(3));
    let env: Value = serde_json::from_slice(&not_found.stdout).unwrap();
    assert_eq!(env["ok"], false);
    assert_eq!(env["error"]["code"], "not_found");

    // Duplicate create -> ExitCode::Conflict (4) and error.code == "conflict"
    run(
        &root,
        &["spec", "create", "s1", "--title", "S1", "--format", "json"],
    );
    let conflict = output(
        &root,
        &["spec", "create", "s1", "--title", "S1", "--format", "json"],
    );
    assert_eq!(conflict.status.code(), Some(4));
    let env: Value = serde_json::from_slice(&conflict.stdout).unwrap();
    assert_eq!(env["ok"], false);
    assert_eq!(env["error"]["code"], "conflict");

    // --quiet suppresses stdout/stderr on both success and error
    let quiet_ok = output(&root, &["spec", "show", "s1", "--quiet", "--format", "json"]);
    assert!(quiet_ok.status.success());
    assert!(quiet_ok.stdout.is_empty());
    assert!(quiet_ok.stderr.is_empty());

    let quiet_err = output(
        &root,
        &["spec", "show", "missing-id", "--quiet", "--format", "json"],
    );
    assert_eq!(quiet_err.status.code(), Some(3));
    assert!(quiet_err.stdout.is_empty());
    assert!(quiet_err.stderr.is_empty());

    let _ = fs::remove_dir_all(root);
}

#[test]
fn filtered_spec_list_retains_all_plans_and_specs_in_index() {
    let root = project("list-retains-index");
    run(&root, &["init", "--format", "json"]);
    run(
        &root,
        &["spec", "create", "s-draft", "--title", "Draft Spec", "--format", "json"],
    );
    run(
        &root,
        &["spec", "create", "s-active", "--title", "Active Spec", "--format", "json"],
    );
    run(&root, &["spec", "start", "s-active", "--format", "json"]);
    run(
        &root,
        &[
            "plan",
            "create",
            "p1",
            "--title",
            "Plan 1",
            "--spec",
            "s-active",
            "--format",
            "json",
        ],
    );

    let filtered_specs = run(&root, &["spec", "list", "--status", "active", "--format", "json"]);
    assert_eq!(filtered_specs["count"], 1);
    assert_eq!(filtered_specs["specs"][0]["id"], "s-active");

    let plans = run(&root, &["plan", "list", "--format", "json"]);
    assert_eq!(plans["count"], 1);
    assert_eq!(plans["plans"][0]["id"], "p1");

    let all_specs = run(&root, &["spec", "list", "--format", "json"]);
    assert_eq!(all_specs["count"], 2);

    let _ = fs::remove_dir_all(root);
}

#[test]
fn doctor_reports_index_fresh_after_init_and_list() {
    let root = project("doctor-fresh-after-list");
    run(&root, &["init", "--format", "json"]);
    run(&root, &["spec", "list", "--format", "json"]);

    let doctor = run(&root, &["doctor", "--format", "json"]);
    assert_eq!(doctor["storeRootExists"], true);
    assert_eq!(doctor["lockWritable"], true);
    assert_eq!(doctor["indexFresh"], true);

    let _ = fs::remove_dir_all(root);
}

#[test]
fn invalid_cli_flags_and_quiet_capabilities_completions() {
    let root = project("cli-errors-and-quiet");

    for flag in ["--format", "--robot"] {
        let mut args = vec!["spec", "list", "--bogus-flag"];
        if flag == "--format" {
            args.extend(["--format", "json"]);
        } else {
            args.push("--robot");
        }
        let out = output(&root, &args);
        assert_eq!(out.status.code(), Some(2));
        let env: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(env["ok"], false);
        assert_eq!(env["error"]["code"], "usage");
    }

    let quiet_caps = output(&root, &["capabilities", "--quiet"]);
    assert!(quiet_caps.status.success());
    assert!(quiet_caps.stdout.is_empty());
    assert!(quiet_caps.stderr.is_empty());

    let quiet_comp = output(&root, &["completions", "bash", "--quiet"]);
    assert!(quiet_comp.status.success());
    assert!(quiet_comp.stdout.is_empty());
    assert!(quiet_comp.stderr.is_empty());

    let _ = fs::remove_dir_all(root);
}

#[test]
fn cli_merge_driver_clean_and_conflict() {
    let root = project("merge-driver");
    let base = root.join("base.jsonl");
    let ours = root.join("ours.jsonl");
    let theirs = root.join("theirs.jsonl");

    // Clean 3-way merge: ours adds s2, theirs adds s3
    fs::write(&base, "{\"id\":\"s1\",\"title\":\"Base\"}\n").unwrap();
    fs::write(
        &ours,
        "{\"id\":\"s1\",\"title\":\"Base\"}\n{\"id\":\"s2\",\"title\":\"Ours\"}\n",
    )
    .unwrap();
    fs::write(
        &theirs,
        "{\"id\":\"s1\",\"title\":\"Base\"}\n{\"id\":\"s3\",\"title\":\"Theirs\"}\n",
    )
    .unwrap();

    let clean = Command::new(env!("CARGO_BIN_EXE_espalier"))
        .current_dir(&root)
        .args([
            "merge-driver",
            base.to_str().unwrap(),
            ours.to_str().unwrap(),
            theirs.to_str().unwrap(),
            ".espalier/specs.jsonl",
        ])
        .output()
        .unwrap();
    assert!(
        clean.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&clean.stderr)
    );
    let merged = fs::read_to_string(&ours).unwrap();
    assert!(merged.contains("\"id\":\"s1\""));
    assert!(merged.contains("\"id\":\"s2\""));
    assert!(merged.contains("\"id\":\"s3\""));

    // Conflict: both modify s1 differently
    fs::write(&ours, "{\"id\":\"s1\",\"title\":\"OursEdit\"}\n").unwrap();
    fs::write(&theirs, "{\"id\":\"s1\",\"title\":\"TheirsEdit\"}\n").unwrap();
    let conflict = Command::new(env!("CARGO_BIN_EXE_espalier"))
        .current_dir(&root)
        .args([
            "merge-driver",
            base.to_str().unwrap(),
            ours.to_str().unwrap(),
            theirs.to_str().unwrap(),
            ".espalier/specs.jsonl",
        ])
        .output()
        .unwrap();
    assert_eq!(conflict.status.code(), Some(4));
    assert!(!conflict.stderr.is_empty());

    let _ = fs::remove_dir_all(root);
}

#[test]
fn cli_init_configures_gitattributes_and_git_driver() {
    let root = project("init-git-driver");
    let git_init = Command::new("git")
        .current_dir(&root)
        .args(["init"])
        .output()
        .unwrap();
    assert!(git_init.status.success());

    fs::write(
        root.join(".gitattributes"),
        ".espalier/*.jsonl merge=union\n*.md text\n",
    )
    .unwrap();

    run(&root, &["init", "--format", "json"]);

    let gitattributes = fs::read_to_string(root.join(".gitattributes")).unwrap();
    assert!(!gitattributes.contains(".espalier/*.jsonl merge=union"));
    assert!(gitattributes.contains(".espalier/specs.jsonl merge=espalier-jsonl"));
    assert!(gitattributes.contains(".espalier/plans.jsonl merge=espalier-jsonl"));
    assert!(gitattributes.contains(".espalier/receipts.jsonl merge=espalier-jsonl"));
    assert!(gitattributes.contains("*.md text"));

    let driver = Command::new("git")
        .current_dir(&root)
        .args(["config", "--get", "merge.espalier-jsonl.driver"])
        .output()
        .unwrap();
    assert!(driver.status.success());
    assert_eq!(
        String::from_utf8_lossy(&driver.stdout).trim(),
        "espalier merge-driver %O %A %B %P"
    );

    let _ = fs::remove_dir_all(root);
}

#[test]
fn cli_doctor_reports_merge_strategy_status() {
    let root = project("doctor-merge-strategy");
    let git_init = Command::new("git")
        .current_dir(&root)
        .args(["init"])
        .output()
        .unwrap();
    assert!(git_init.status.success());

    run(&root, &["init", "--format", "json"]);
    let doctor = run(&root, &["doctor", "--format", "json"]);
    assert_eq!(doctor["mergeStrategy"]["inGitRepo"], true);
    assert_eq!(doctor["mergeStrategy"]["gitattributesConfigured"], true);
    assert_eq!(doctor["mergeStrategy"]["driverRegistered"], true);
    assert_eq!(
        doctor["mergeStrategy"]["driver"],
        "espalier merge-driver %O %A %B %P"
    );
    assert_eq!(
        doctor["mergeStrategy"]["attributes"][".espalier/specs.jsonl"],
        "espalier-jsonl"
    );

    let _ = fs::remove_dir_all(root);
}
