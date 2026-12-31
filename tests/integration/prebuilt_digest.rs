//! CLI `--prebuilt-digest` fail-closed verification on `maypop publish`.

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use sha2::{Digest, Sha256};

use super::common;

fn canonical_bundle_digest(entries: &[(&str, &[u8])]) -> String {
    let mut sorted = entries.to_vec();
    sorted.sort_by_key(|(path, _)| *path);
    let mut hasher = Sha256::new();
    hasher.update(b"maypop-prebuilt-bundle-v1\n");
    for (path, bytes) in sorted {
        hasher.update(b"file\0");
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(bytes.len().to_string().as_bytes());
        hasher.update(b"\0");
        hasher.update(bytes);
        hasher.update(b"\n");
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn read_request_line(stream: &mut TcpStream) -> String {
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut bytes = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        if bytes.windows(4).any(|part| part == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&bytes)
        .lines()
        .next()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn prebuilt_digest_mismatch_fails_closed_without_running_build_or_uploading() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("app");
    fs::create_dir_all(repo.join("dist")).unwrap();
    let build_marker = dir.path().join("build-ran");
    let app_id = "11111111-1111-4111-8111-111111111112";

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let api_url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let req_clone = Arc::clone(&requests);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop);
    let server_api = api_url.clone();
    let server = std::thread::spawn(move || {
        while !stop_clone.load(Ordering::Relaxed) {
            if let Ok((mut stream, _)) = listener.accept() {
                let first_line = read_request_line(&mut stream);
                req_clone.lock().unwrap().push(first_line.clone());
                let body = if first_line.starts_with("GET /cli/me ") {
                    serde_json::json!({
                        "id": "user-id",
                        "username": "test",
                        "email": "test@example.invalid",
                        "gitUserId": "user-id",
                        "gitServerUrl": format!("{server_api}/git")
                    })
                    .to_string()
                } else {
                    "{}".to_string()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });

    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&["config", "maypop.app-id", app_id]);
    git(&["config", "maypop.api-url", &api_url]);
    git(&[
        "remote",
        "add",
        "maypop",
        &format!("{api_url}/git/apps/{app_id}"),
    ]);

    let build_cmd = format!(
        "[\"sh\", \"-c\", \"touch {}\"]",
        build_marker.display().to_string().replace('\\', "\\\\")
    );
    fs::write(
        repo.join("maypop.toml"),
        format!("[build]\nframework = \"vite\"\ncommand = {build_cmd}\n"),
    )
    .unwrap();
    fs::write(repo.join(".gitignore"), "dist/\n").unwrap();
    fs::write(repo.join("index.html"), "<h1>app</h1>\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "initial"]);

    let good_html = b"<h1>verified</h1>\n";
    fs::write(repo.join("dist/index.html"), good_html).unwrap();
    let expected_digest = canonical_bundle_digest(&[("index.html", good_html)]);

    fs::write(repo.join("dist/index.html"), b"<h1>tampered</h1>\n").unwrap();

    let output = Command::new(common::maypop_bin())
        .args([
            "--url",
            &api_url,
            "publish",
            "--prebuilt-digest",
            &expected_digest,
        ])
        .current_dir(&repo)
        .env("MAYPOP_TOKEN", "test-token")
        .output()
        .unwrap();

    stop.store(true, Ordering::Relaxed);
    server.join().unwrap();

    assert!(
        !output.status.success(),
        "mismatched --prebuilt-digest must exit non-zero"
    );
    assert!(
        !build_marker.exists(),
        "mismatched --prebuilt-digest must not run fallback build.command"
    );
    let recorded = requests.lock().unwrap().clone();
    assert_eq!(
        recorded.len(),
        1,
        "mismatched --prebuilt-digest must fail before any git push or bundle upload, got: {recorded:?}"
    );
    assert!(
        recorded[0].starts_with("GET /cli/me "),
        "expected only GET /cli/me before local digest check, got: {recorded:?}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("did not match --prebuilt-digest"),
        "unexpected stderr: {stderr}"
    );
}
