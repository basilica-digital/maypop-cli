use std::{fs, process::Command};

#[test]
fn bundle_preserves_prebuilt_components_without_credentials() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("maypop.toml"),
        "[functions.check]\nsource = 'check.wasm'\n",
    )
    .unwrap();
    let bytes = b"\0asm\x0d\0\x01\0";
    fs::write(root.path().join("check.wasm"), bytes).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_maypop"))
        .current_dir(root.path())
        .args(["functions", "bundle"])
        .env_remove("MAYPOP_TOKEN")
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["check"]["wasm"],
        "AGFzbQ0AAQA="
    );
}

#[test]
fn stats_and_throttled_invocations_preserve_personal_allowance() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let quota = serde_json::json!({"scope":"app","resource":"calls","retryAfterSeconds":2,"limit":100,"used":100,"remaining":0,"resetsAt":"2027-01-01T00:00:00Z"});
    for (args, status, body) in [
        (
            vec!["stats", "--days", "7"],
            "200 OK",
            serde_json::json!({"quota":quota}),
        ),
        (
            vec!["invoke", "check"],
            "429 Too Many Requests",
            serde_json::json!({"status":"rate_limited","quota":quota}),
        ),
    ] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            for (code, data) in [
                ("200 OK", r#"{"token":"session"}"#.to_string()),
                (status, body.to_string()),
            ] {
                let (mut stream, _) = server.accept().unwrap();
                let mut buf = [0; 4096];
                let n = stream.read(&mut buf).unwrap();
                let request = String::from_utf8_lossy(&buf[..n]);
                if data.contains("session") {
                    assert!(request.starts_with("POST /app-sessions "));
                } else {
                    assert!(
                        request
                            .to_lowercase()
                            .contains("authorization: bearer session")
                    );
                    if code == "200 OK" {
                        assert!(request.starts_with("GET /app-api/functions/stats?days=7 "));
                    }
                }
                write!(stream,"HTTP/1.1 {code}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{data}",data.len()).unwrap();
            }
        });
        let root = tempfile::tempdir().unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_maypop"))
            .current_dir(root.path())
            .args([
                "--url",
                &url,
                "functions",
                "--app",
                "11111111-1111-4111-8111-111111111111",
                "--json",
            ])
            .args(args)
            .env("MAYPOP_TOKEN", "test-token")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        worker.join().unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["quota"],
            quota
        );
    }
}

#[test]
fn deploy_sends_title_non_elevated_default_and_the_input_schema_file_as_json() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("maypop.toml"),
        "[functions.reply]\nsource = 'reply.wasm'\ntitle = 'Reply'\ninput_schema = 'reply.schema.json'\n\n[functions.count]\nsource = 'reply.wasm'\nelevated = true\ninput_schema = { type = 'object', required = ['prefix'] }\n",
    )
    .unwrap();
    fs::write(root.path().join("reply.wasm"), b"\0asm\x0d\0\x01\0").unwrap();
    fs::write(
        root.path().join("reply.schema.json"),
        r#"{"type":"object","properties":{"text":{"type":"string"}}}"#,
    )
    .unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        let mut request = Vec::new();
        let mut buf = [0; 65536];
        loop {
            let n = stream.read(&mut buf).unwrap();
            request.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&request);
            if let Some(end) = text.find("\r\n\r\n") {
                let length: usize = text[..end]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse().unwrap())
                    })
                    .unwrap_or(0);
                if request.len() >= end + 4 + length {
                    let body = request[end + 4..].to_vec();
                    let data = r#"{"deployed":2}"#;
                    write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{data}",data.len()).unwrap();
                    return serde_json::from_slice::<serde_json::Value>(&body).unwrap();
                }
            }
        }
    });
    let result = Command::new(env!("CARGO_BIN_EXE_maypop"))
        .current_dir(root.path())
        .args([
            "--url",
            &url,
            "functions",
            "--app",
            "11111111-1111-4111-8111-111111111111",
            "--json",
            "deploy",
        ])
        .env("MAYPOP_TOKEN", "test-token")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let bundle = worker.join().unwrap();
    let reply = &bundle["reply"]["config"];
    assert_eq!(reply["title"], "Reply");
    assert!(reply.get("source").is_none());
    assert_eq!(reply["access"], "none");
    assert_eq!(reply["elevated"], false);
    assert_eq!(
        reply["input_schema"]["properties"]["text"]["type"],
        "string"
    );
    assert_eq!(bundle["count"]["config"]["elevated"], true);
    assert_eq!(
        bundle["count"]["config"]["input_schema"]["required"][0],
        "prefix"
    );
}

#[test]
fn local_invoke_uses_only_the_loopback_session() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        for (path, response) in [
            ("GET /_maypop/session ", r#"{"token":"local-session"}"#),
            (
                "POST /app-api/functions/score/invoke ",
                r#"{"status":"accepted","data":42}"#,
            ),
        ] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut buf = [0; 4096];
            let n = socket.read(&mut buf).unwrap();
            let request = String::from_utf8_lossy(&buf[..n]);
            assert!(request.starts_with(path));
            assert!(!request.contains("remote-secret"));
            if path.starts_with("POST") {
                assert!(
                    request
                        .to_lowercase()
                        .contains("authorization: bearer local-session")
                );
            }
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response}",
                response.len()
            )
            .unwrap();
        }
    });
    let out = Command::new(env!("CARGO_BIN_EXE_maypop"))
        .args([
            "functions",
            "invoke",
            "score",
            "--local",
            "--port",
            &port.to_string(),
        ])
        .env("MAYPOP_TOKEN", "remote-secret")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    server.join().unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["data"],
        42
    );
}
