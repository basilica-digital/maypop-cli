//! `maypop policy check`, and the same check at the start of `maypop publish`.

use std::{
    fs,
    net::TcpListener,
    path::Path,
    process::{Command, Output},
};

use serde_json::{Value, json};

use super::common;

const KV: &str = ".maypop/kv-policy.json";
const DRIVE: &str = ".maypop/drive-policy.json";
const VALID: &str = r#"{"schemaVersion": 1, "mode": "shared_app_data"}"#;
const MISNAMED_VERSION: &str = r#"{"version": 1}"#;

fn write(app: &Path, path: &str, content: &str) {
    let file = app.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, content).unwrap();
}

/// Runs signed out, with a server address nothing answers.
fn maypop(directory: &Path, args: &[&str]) -> Output {
    Command::new(common::maypop_bin())
        .args(args)
        .current_dir(directory)
        .env("MAYPOP_CONFIG_DIR", directory.join("no-credentials"))
        .env("MAYPOP_URL", "http://127.0.0.1:9")
        .env_remove("MAYPOP_TOKEN")
        .env_remove("MAYPOP_PROFILE")
        .output()
        .unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn check_gives_every_policy_file_the_verdict_a_publish_gives_it() {
    let verdicts: Vec<Value> =
        serde_json::from_str(include_str!("../../policy-manifest/verdicts.json")).unwrap();
    for verdict in verdicts {
        let app = tempfile::tempdir().unwrap();
        let path = verdict["path"].as_str().unwrap();
        write(app.path(), path, verdict["content"].as_str().unwrap());
        let output = maypop(app.path(), &["policy", "check", "--json"]);
        let error = &verdict["error"];
        assert_eq!(output.status.success(), error.is_null(), "{verdict}");
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            json!({"valid": error.is_null(), "files": [{"path": path, "error": error}]}),
            "{verdict}"
        );
    }
}

#[test]
fn check_names_every_invalid_file_and_why() {
    let app = tempfile::tempdir().unwrap();
    write(app.path(), KV, MISNAMED_VERSION);
    write(app.path(), DRIVE, r#"{"schemaVersion": 2}"#);
    let output = maypop(app.path(), &["policy", "check"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = stderr(&output);
    assert!(
        stderr.contains(&format!(
            "{KV} is not a valid KV policy: unknown field `version`"
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!(
            "{DRIVE} is not a valid drive policy: unsupported drive policy schema version 2"
        )),
        "{stderr}"
    );
}

#[test]
fn check_passes_an_app_with_no_policy_files() {
    let app = tempfile::tempdir().unwrap();
    let output = maypop(app.path(), &["policy", "check"]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn check_finds_the_policies_from_a_folder_inside_the_repository() {
    let app = tempfile::tempdir().unwrap();
    fs::create_dir_all(app.path().join(".git")).unwrap();
    fs::create_dir_all(app.path().join("src/pages")).unwrap();
    write(app.path(), KV, MISNAMED_VERSION);
    let output = maypop(&app.path().join("src/pages"), &["policy", "check"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
}

#[test]
fn check_refuses_a_file_too_large_for_a_publish_to_read() {
    let app = tempfile::tempdir().unwrap();
    write(
        app.path(),
        KV,
        &format!("{VALID}{}", " ".repeat(256 * 1024)),
    );
    let output = maypop(app.path(), &["policy", "check"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains(&format!("{KV} is larger than 262144 bytes")),
        "{}",
        stderr(&output)
    );
}

#[cfg(unix)]
#[test]
fn check_never_quotes_a_file_a_policy_links_to() {
    let app = tempfile::tempdir().unwrap();
    write(app.path(), "secret", r#""hunter2""#);
    fs::create_dir(app.path().join(".maypop")).unwrap();
    std::os::unix::fs::symlink(app.path().join("secret"), app.path().join(KV)).unwrap();
    let output = maypop(app.path(), &["policy", "check"]);
    assert!(output.status.success());
    assert!(!stderr(&output).contains("hunter2"));
}

/// Publishes a committed app whose build leaves `built` behind, to a server
/// that records whether anything reached it.
fn publish(policy: Option<&str>) -> (Output, bool, bool) {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    let built = dir.path().join("built");
    fs::create_dir(&app).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let api_url = format!("http://{}", listener.local_addr().unwrap());
    let git = |args: &[&str]| {
        let status = Command::new("git").args(args).current_dir(&app).status();
        assert!(status.unwrap().success());
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&[
        "config",
        "maypop.app-id",
        "11111111-1111-4111-8111-111111111113",
    ]);
    git(&["config", "maypop.api-url", &api_url]);
    let command = json!(["sh", "-c", format!("touch '{}'", built.display())]);
    write(
        &app,
        "maypop.toml",
        &format!("[build]\nframework = \"vite\"\ncommand = {command}\n"),
    );
    if let Some(policy) = policy {
        write(&app, KV, policy);
    }
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "initial"]);

    let publish = Command::new(common::maypop_bin())
        .args(["publish", "--api-url", &api_url])
        .current_dir(&app)
        .env("MAYPOP_CONFIG_DIR", dir.path().join("no-credentials"))
        .env("MAYPOP_TOKEN", "test-token")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let waiter = std::thread::spawn(move || publish.wait_with_output().unwrap());
    let mut reached = false;
    while !waiter.is_finished() {
        // Dropping the connection ends a publish that got this far.
        reached |= listener.accept().is_ok();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    (waiter.join().unwrap(), reached, built.exists())
}

#[test]
fn publish_refuses_an_invalid_policy_before_it_builds_pushes_or_uploads() {
    let (output, reached, built) = publish(Some(MISNAMED_VERSION));
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains(&format!("{KV} is not a valid KV policy: unknown field")),
        "{}",
        stderr(&output)
    );
    assert!(!reached, "an invalid policy reached the server");
    assert!(!built, "an invalid policy was built");
}

#[test]
fn publish_goes_on_for_a_valid_policy_and_for_none() {
    for policy in [Some(VALID), None] {
        let (output, reached, _) = publish(policy);
        assert!(reached, "{policy:?}: {}", stderr(&output));
    }
}
