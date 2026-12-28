use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
    time::Duration,
};

use super::*;

const APP: &str = "00000000-0000-0000-0000-0000000000aa";

struct Hit {
    method: String,
    target: String,
    body: Vec<u8>,
}

fn session(api_url: &str) -> Session {
    Session {
        app_id: APP.parse().unwrap(),
        api_url: api_url.into(),
        http: crate::http::client_builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap(),
    }
}

fn serve<F>(handler: F) -> (String, Arc<Mutex<Vec<Hit>>>)
where
    F: Fn(&Hit) -> (u16, String) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&hits);
    std::thread::spawn(move || {
        while let Ok((stream, _)) = listener.accept() {
            let hit = read_hit(stream.try_clone().unwrap());
            let (status, body) = handler(&hit);
            recorded.lock().unwrap().push(hit);
            write_response(stream, status, &body);
        }
    });
    (url, hits)
}

fn read_hit(stream: std::net::TcpStream) -> Hit {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    reader.read_line(&mut request).unwrap();
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        if line == "\r\n" || line.is_empty() {
            break;
        }
    }
    let mut body = vec![0; length];
    if length > 0 {
        reader.read_exact(&mut body).unwrap();
    }
    Hit {
        method,
        target,
        body,
    }
}

fn write_response(mut stream: std::net::TcpStream, status: u16, body: &str) {
    let text = match status {
        200 => "200 OK",
        204 => "204 No Content",
        403 => "403 Forbidden",
        404 => "404 Not Found",
        _ => "500 Internal Server Error",
    };
    let header = format!(
        "HTTP/1.1 {text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body.as_bytes());
}

fn paths(hits: &Mutex<Vec<Hit>>) -> Vec<String> {
    hits.lock()
        .unwrap()
        .iter()
        .map(|hit| format!("{} {}", hit.method, hit.target))
        .collect()
}

fn entry(color: &str) -> String {
    format!(
        r#"{{"key":"theme","value":{{"color":"{color}"}},"size":18,"authorPseudonymousMemberId":"00000000-0000-0000-0000-000000000002","updatedAt":"2026-01-01T00:00:00Z"}}"#
    )
}

fn serve_drive() -> (String, Arc<Mutex<Vec<Hit>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&hits);
    let presign = url.clone();
    std::thread::spawn(move || {
        while let Ok((stream, _)) = listener.accept() {
            let hit = read_hit(stream.try_clone().unwrap());
            let (status, body) = drive_reply(&presign, &hit);
            recorded.lock().unwrap().push(hit);
            write_response(stream, status, &body);
        }
    });
    (url, hits)
}

fn drive_reply(api: &str, hit: &Hit) -> (u16, String) {
    drive_reply_filing(api, hit, false)
}

fn serve_drive_filing_rejected() -> (String, Arc<Mutex<Vec<Hit>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&hits);
    let presign = url.clone();
    std::thread::spawn(move || {
        while let Ok((stream, _)) = listener.accept() {
            let hit = read_hit(stream.try_clone().unwrap());
            let (status, body) = drive_reply_filing(&presign, &hit, true);
            recorded.lock().unwrap().push(hit);
            write_response(stream, status, &body);
        }
    });
    (url, hits)
}

fn drive_reply_filing(api: &str, hit: &Hit, reject_filing: bool) -> (u16, String) {
    let path = hit.target.split('?').next().unwrap_or(hit.target.as_str());
    if hit.method == "GET" && path.ends_with("/data/drive") && !path.ends_with("/data/drive/file") {
        return (
            200,
            r#"{"files":[{"name":"notes/hello.txt","size":4,"mimeType":"text/plain","authorPseudonymousMemberId":"00000000-0000-0000-0000-000000000002","createdAt":"2026-01-01T00:00:00Z","url":"http://127.0.0.1:9/do-not-fetch?X-Goog-Signature=secret"}]}"#.into(),
        );
    }
    if hit.method == "POST" && path == "/uploads/presign" {
        return (
            200,
            format!(r#"{{"url":"{api}/gcs","fields":{{"key":"v"}},"cid":"cid-1"}}"#),
        );
    }
    if hit.method == "POST" && path == "/gcs" {
        return (204, String::new());
    }
    if hit.method == "POST" && path == "/uploads/cid-1/confirm" {
        return (200, r#"{"cid":"cid-1","status":"confirmed"}"#.into());
    }
    if hit.method == "PUT" && path.ends_with("/data/drive/file") {
        let body = String::from_utf8_lossy(&hit.body);
        if body.contains(WRITE_PROBE_CID) {
            return (404, r#"{"code":"not_found"}"#.into());
        }
        if reject_filing {
            return (403, r#"{"code":"forbidden"}"#.into());
        }
        return (
            200,
            r#"{"name":"notes/hello.txt","size":5,"mimeType":"text/plain","authorPseudonymousMemberId":"00000000-0000-0000-0000-000000000002","createdAt":"2026-01-02T00:00:00Z"}"#.into(),
        );
    }
    (500, format!("unexpected {} {}", hit.method, hit.target))
}

mod drive;
mod kv;
