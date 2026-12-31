//! The link access `maypop init` asks the server to create an app with.

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    time::Duration,
};

use super::common;

fn answer(mut stream: TcpStream, body: &str) -> String {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let n = stream.read(&mut buffer).unwrap();
        assert_ne!(n, 0);
        bytes.extend_from_slice(&buffer[..n]);
        let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") else {
            continue;
        };
        let headers = String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase();
        let length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .map_or(0, |value| value.trim().parse().unwrap());
        if bytes.len() >= end + 4 + length {
            break;
        }
    }
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn init_does_not_widen_a_public_app_declared_view_only() {
    let directory = std::env::temp_dir().join(format!("maypop-init-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("maypop.toml"),
        "[app]\nname = \"Example\"\nvisibility = \"public\"\nlink_access = \"view\"\n\n[build]\nframework = \"static\"\n",
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api_url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        answer(
            listener.accept().unwrap().0,
            r#"{"id":"22222222-2222-4222-8222-222222222222","username":"example","email":"example@example.com","gitUserId":"example"}"#,
        );
        answer(
            listener.accept().unwrap().0,
            r#"{"appId":"11111111-1111-4111-8111-111111111111"}"#,
        )
    });
    let output = Command::new(common::maypop_bin())
        .args(["--api-url", &api_url, "init"])
        .arg(&directory)
        .env("MAYPOP_TOKEN", "test-token")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let request = server.join().unwrap();
    std::fs::remove_dir_all(directory).unwrap();
    assert!(request.starts_with("POST /cli/apps "));
    let body: serde_json::Value =
        serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["visibility"], "public");
    assert_eq!(body["linkAccess"], "view");
}
