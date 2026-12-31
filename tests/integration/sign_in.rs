use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::PathBuf,
    process::Command,
};

use serde_json::{Value, json};

use super::common;

const TERMS: &str = "Open maypop.ai and accept the terms to keep using Maypop.";

fn maypop(args: &[&str], config: &PathBuf, replies: Vec<(&'static str, Value)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for (status, body) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while line != "\r\n" {
                line.clear();
                reader.read_line(&mut line).unwrap();
            }
            let body = body.to_string();
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let output = Command::new(common::maypop_bin())
        .args(["--url", &url])
        .args(args)
        .env("MAYPOP_CONFIG_DIR", config)
        .env_remove("MAYPOP_PROFILE")
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap()
}

fn no_profiles() -> PathBuf {
    std::env::temp_dir().join(uuid::Uuid::new_v4().to_string())
}

// INTENT(status_gives_the_reason_the_server_refused_the_login): `status` called every refusal
// "token expired or revoked", so people signed in again while the plan or new terms blocked a login
// that was still valid.
#[test]
fn status_gives_the_reason_the_server_refused_the_login() {
    for (status, body, reason) in [
        (
            "402 Payment Required",
            json!({"code": "plan_required", "error": "The Maypop CLI is included with Pro.", "billingUrl": "https://example.com/billing"}),
            "The Maypop CLI is included with Pro. Upgrade at https://example.com/billing",
        ),
        (
            "403 Forbidden",
            json!({"code": "terms_required", "error": TERMS}),
            TERMS,
        ),
        (
            "401 Unauthorized",
            json!({"code": "unauthorized", "error": "unauthorized"}),
            "token expired or revoked",
        ),
    ] {
        let output = maypop(
            &["--token", "mpat_test", "status"],
            &no_profiles(),
            vec![("200 OK", json!({})), (status, body)],
        );
        assert!(
            output.ends_with(&format!("Authenticated: no ({reason})\n")),
            "{output}"
        );
    }
}

// INTENT(the_printed_approval_link_opens_the_request): `auth --no-browser` printed the page without
// the code, and the page then refused it with "This authorization link has no code".
#[test]
fn the_printed_approval_link_opens_the_request() {
    let link = "http://localhost:1420/cli/auth?code=ZELLJC3J";
    let output = maypop(
        &["auth", "--no-browser"],
        &no_profiles(),
        vec![
            (
                "200 OK",
                json!({
                    "deviceCode": "mda1.x.y", "userCode": "ZELL-JC3J",
                    "verificationUri": "http://localhost:1420/cli/auth",
                    "verificationUriComplete": link, "expiresIn": 600, "interval": 1
                }),
            ),
            ("200 OK", json!({"status": "expired"})),
        ],
    );
    assert!(output.lines().any(|line| line.trim() == link), "{output}");
}

#[test]
fn untrusted_verification_url_is_rejected_without_printing() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let malicious = "https://evil.example/cli/auth?code=ZELLJC3J";
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        while line != "\r\n" {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
        let body = json!({
            "deviceCode": "mda1.x.y",
            "userCode": "ZELL-JC3J",
            "verificationUri": "https://evil.example/cli/auth",
            "verificationUriComplete": malicious,
            "expiresIn": 600,
            "interval": 1
        })
        .to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });

    let output = Command::new(common::maypop_bin())
        .args(["--url", &url, "auth", "--no-browser"])
        .env("MAYPOP_CONFIG_DIR", no_profiles())
        .env_remove("MAYPOP_PROFILE")
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!stdout.contains(malicious), "stdout: {stdout}");
    assert!(
        !stdout.contains("Authorize this device"),
        "stdout: {stdout}"
    );
    assert!(
        stderr.contains("refusing to open verification URL"),
        "stderr: {stderr}"
    );
}
