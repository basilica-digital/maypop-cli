//! CLI content rating requests and effective-rating output.

use std::{
    io::{Read, Write},
    net::TcpListener,
    process::Command,
    time::Duration,
};

#[test]
fn apply_sends_the_declaration_and_shows_the_rating_in_force() {
    let directory = std::env::temp_dir().join(format!("maypop-rating-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(&directory)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    git(&[
        "config",
        "maypop.app-id",
        "11111111-1111-4111-8111-111111111111",
    ]);
    let api_url = format!("http://{}", listener.local_addr().unwrap());
    git(&["config", "maypop.api-url", &api_url]);
    std::fs::write(
        directory.join("maypop.toml"),
        "[app]\ncontent_rating = \"general\"\n",
    )
    .unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let n = stream.read(&mut buffer).unwrap();
            bytes.extend_from_slice(&buffer[..n]);
            if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..end]);
                let length: usize = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse().unwrap())
                    })
                    .unwrap();
                if bytes.len() >= end + 4 + length {
                    break;
                }
            }
            assert_ne!(n, 0);
        }
        let request = String::from_utf8(bytes).unwrap();
        let body = r#"{"id":"11111111-1111-4111-8111-111111111111","name":"Example","description":null,"visibility":"private","linkAccess":"request","allowRemixing":true,"contentRating":"mature","tags":[],"thumbnailCid":null,"latestVersion":0,"stableVersion":0}"#;
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        request
    });
    let output = Command::new(env!("CARGO_BIN_EXE_maypop"))
        .args(["--api-url", &api_url, "app", "apply"])
        .current_dir(&directory)
        .env("MAYPOP_TOKEN", "test-token")
        .output()
        .unwrap();
    let request = server.join().unwrap();
    std::fs::remove_dir_all(directory).unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(request.starts_with("PUT /cli/apps/11111111-1111-4111-8111-111111111111 "));
    let body = request.split_once("\r\n\r\n").unwrap().1;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(body).unwrap(),
        serde_json::json!({"contentRating":"general"})
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("Content rating: mature"));
}

fn response_info(rating: Option<&str>) -> String {
    let mut app = serde_json::json!({"id":"11111111-1111-4111-8111-111111111111","name":"Example","description":null,"visibility":"private","linkAccess":"request","allowRemixing":true,"tags":[],"thumbnailCid":null,"latestVersion":0,"stableVersion":0});
    if let Some(rating) = rating {
        app["contentRating"] = rating.into();
    }
    app.to_string()
}

fn read_request(stream: &mut std::net::TcpStream) -> String {
    // Accepted sockets can inherit the listener's nonblocking mode on macOS.
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let n = stream.read(&mut buffer).unwrap();
        assert_ne!(n, 0);
        bytes.extend_from_slice(&buffer[..n]);
        if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&bytes[..end]);
            let length: usize = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().unwrap())
                })
                .unwrap_or(0);
            if bytes.len() >= end + 4 + length {
                break;
            }
        }
    }
    String::from_utf8(bytes).unwrap()
}

fn respond(stream: &mut std::net::TcpStream, body: &str) {
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
}

#[test]
fn legacy_server_warns_for_rating_writes_but_info_remains_readable() {
    for (command, config, rating, success) in [
        (
            vec!["app", "apply"],
            "[app]\ncontent_rating = \"mature\"\n",
            None,
            true,
        ),
        (
            vec!["app", "apply"],
            "[app]\ncontent_rating = \"mature\"\n",
            Some("unknown"),
            false,
        ),
        (
            vec!["app", "apply"],
            "[app]\nname = \"Example\"\n",
            None,
            true,
        ),
        (vec!["info"], "[app]\n", None, true),
    ] {
        let directory =
            std::env::temp_dir().join(format!("maypop-legacy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .args(args)
                    .current_dir(&directory)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        git(&["init", "-q"]);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        git(&[
            "config",
            "maypop.app-id",
            "11111111-1111-4111-8111-111111111111",
        ]);
        let api_url = format!("http://{}", listener.local_addr().unwrap());
        git(&["config", "maypop.api-url", &api_url]);
        std::fs::write(directory.join("maypop.toml"), config).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            respond(&mut stream, &response_info(rating));
            request
        });
        let output = Command::new(env!("CARGO_BIN_EXE_maypop"))
            .args(["--url", &api_url])
            .args(command)
            .current_dir(&directory)
            .env("MAYPOP_TOKEN", "test-token")
            .output()
            .unwrap();
        let request = server.join().unwrap();
        std::fs::remove_dir_all(directory).unwrap();
        assert_eq!(
            output.status.success(),
            success,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if !success {
            assert!(request.contains("\"contentRating\":\"mature\""));
            assert!(String::from_utf8_lossy(&output.stderr).contains("unexpected content rating"));
        } else if rating.is_none() && request.contains("\"contentRating\"") {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("not supported by this server yet"));
            assert!(stderr.contains("apply or publish again once it is supported"));
            assert_eq!(stderr.lines().count(), 1);
        } else {
            assert!(!String::from_utf8_lossy(&output.stderr).contains("Warning:"));
        }
    }
}

#[cfg(unix)]
fn run_publish(app_config: &str, effective: Option<&str>) -> (std::process::Output, Vec<String>) {
    use std::os::unix::fs::PermissionsExt;

    let directory =
        std::env::temp_dir().join(format!("maypop-publish-rating-{}", uuid::Uuid::new_v4()));
    let repository = directory.join("repo");
    let bare = directory.join("remote.git");
    std::fs::create_dir_all(&repository).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&repository)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.com"]);
    assert!(
        Command::new("git")
            .args(["init", "--bare", "-q"])
            .arg(&bare)
            .status()
            .unwrap()
            .success()
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    let remote = format!("{api}/git/apps/11111111-1111-4111-8111-111111111111");
    git(&[
        "config",
        "maypop.app-id",
        "11111111-1111-4111-8111-111111111111",
    ]);
    git(&["config", "maypop.api-url", &api]);
    git(&["remote", "add", "maypop", &remote]);
    std::fs::write(
        repository.join("maypop.toml"),
        format!("{app_config}[build]\nframework = \"static\"\n"),
    )
    .unwrap();
    std::fs::write(repository.join("index.html"), "test").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "fixture"]);
    let sha = git(&["rev-parse", "HEAD"]);
    let expected_sha = sha.clone();
    let bin = directory.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let git_wrapper = bin.join("git");
    std::fs::write(
        &git_wrapper,
        "#!/bin/sh\nif [ \"$1\" = \"-C\" ]; then\n  repo=\"$2\"\n  shift 2\n  while [ \"$1\" = \"-c\" ]; do shift 2; done\n  if [ \"$1\" = push ]; then exec \"$TEST_REAL_GIT\" -C \"$repo\" push \"$TEST_BARE\" \"$3\"; fi\n  exec \"$TEST_REAL_GIT\" -C \"$repo\" \"$@\"\nfi\nexec \"$TEST_REAL_GIT\" \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&git_wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let real_git = Command::new("which").arg("git").output().unwrap();
    let real_git = String::from_utf8(real_git.stdout)
        .unwrap()
        .trim()
        .to_string();
    let api_url = api.clone();
    let effective = effective.map(str::to_string);
    let server = std::thread::spawn(move || {
        let mut requests = Vec::new();
        listener.set_nonblocking(true).unwrap();
        for _ in 0..5 {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(_) => return requests,
                }
            };
            let request = read_request(&mut stream);
            let first_line = request.lines().next().unwrap_or_default();
            let (body, done) = if requests.is_empty() {
                (
                    serde_json::json!({"id":"user-id","username":"test","email":"test@example.com","gitUserId":"user-id","gitServerUrl":format!("{api}/git")}).to_string(),
                    false,
                )
            } else if requests.len() == 1 {
                (r#"{"bundleId":"bundle","files":[]}"#.to_string(), false)
            } else if requests.len() == 2 {
                (String::new(), false)
            } else if first_line.starts_with("PUT /cli/apps/11111111-1111-4111-8111-111111111111 ")
            {
                (
                    response_info(effective.as_deref()),
                    effective.as_deref() == Some("unknown"),
                )
            } else if first_line
                .starts_with("POST /cli/apps/11111111-1111-4111-8111-111111111111/publish ")
            {
                (
                    serde_json::json!({"appId":"11111111-1111-4111-8111-111111111111","n":1,"sourceCommitSha":expected_sha}).to_string(),
                    true,
                )
            } else {
                panic!("unexpected request: {first_line}");
            };
            respond(&mut stream, &body);
            requests.push(request);
            if done {
                break;
            }
        }
        requests
    });
    let output = Command::new(env!("CARGO_BIN_EXE_maypop"))
        .args(["publish", "--api-url", &api_url])
        .current_dir(&repository)
        .env("MAYPOP_TOKEN", "test-token")
        .env("TEST_REAL_GIT", real_git)
        .env("TEST_BARE", &bare)
        .env(
            "PATH",
            std::env::join_paths(
                std::iter::once(bin)
                    .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        )
        .output()
        .unwrap();
    let requests = server.join().unwrap();
    std::fs::remove_dir_all(directory).unwrap();
    (output, requests)
}

#[test]
#[cfg(unix)]
fn publish_with_declared_rating_warns_for_legacy_servers_and_rejects_unexpected_ratings() {
    for (declaration, effective) in [
        ("mature", None),
        ("general", None),
        ("mature", Some("general")),
        ("general", Some("mature")),
        ("mature", Some("unknown")),
    ] {
        let app = format!("[app]\ncontent_rating = \"{declaration}\"\n");
        let (output, requests) = run_publish(&app, effective);
        assert_eq!(
            output.status.success(),
            effective != Some("unknown"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            requests.len() >= 4,
            "requests: {}, stderr: {}",
            requests.len(),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(requests[3].starts_with("PUT /cli/apps/11111111-1111-4111-8111-111111111111 "));
        let payload = requests[3].split_once("\r\n\r\n").unwrap().1;
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(payload).unwrap(),
            serde_json::json!({"contentRating":declaration})
        );
        if effective == Some("unknown") {
            assert!(String::from_utf8_lossy(&output.stderr).contains("unexpected content rating"));
            assert_eq!(requests.len(), 4);
        } else {
            assert_eq!(requests.len(), 5);
            assert!(
                requests[4]
                    .starts_with("POST /cli/apps/11111111-1111-4111-8111-111111111111/publish ")
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            if effective.is_none() {
                assert!(stderr.contains("not supported by this server yet"));
                assert!(stderr.contains("apply or publish again once it is supported"));
                assert_eq!(stderr.lines().count(), 1);
            } else {
                assert!(!stderr.contains("Warning:"));
            }
        }
    }
}

#[test]
#[cfg(unix)]
fn publish_skips_content_rating_put_when_undeclared() {
    for app in ["", "[app]\nname = \"Example\"\n"] {
        let (output, requests) = run_publish(app, None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert!(
            !requests
                .iter()
                .any(|request| request.starts_with("PUT /cli/apps/")),
            "undeclared content_rating must not PUT /cli/apps/:id: {requests:?}"
        );
        assert_eq!(requests.len(), 4, "requests: {requests:?}");
        assert!(
            requests[3].starts_with("POST /cli/apps/11111111-1111-4111-8111-111111111111/publish ")
        );
        assert!(!stderr.contains("Warning:"), "{stderr}");
    }
}
