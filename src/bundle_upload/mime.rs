use std::{fs::File, io::Read, path::Path};

use anyhow::{Context, Result};

const MAGIC_HEADER_LEN: usize = 12;

pub(super) fn sniff_raster_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if bytes.starts_with(b"\xFF\xD8\xFF") {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

pub(super) fn resolve_upload_mime(path: &Path, bytes: &[u8]) -> String {
    sniff_raster_mime(bytes)
        .map(str::to_owned)
        .unwrap_or_else(|| {
            mime_guess::from_path(path)
                .first_or_octet_stream()
                .to_string()
        })
}

pub(super) fn read_file_mime(path: &Path) -> Result<String> {
    let mut file =
        File::open(path).with_context(|| format!("could not read {}", path.display()))?;
    let mut header = [0_u8; MAGIC_HEADER_LEN];
    let mut filled = 0;
    while filled < header.len() {
        let n = file
            .read(&mut header[filled..])
            .with_context(|| format!("could not read {}", path.display()))?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(resolve_upload_mime(path, &header[..filled]))
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{Read, Write},
        net::TcpListener,
        path::Path,
        sync::{Arc, Mutex},
    };

    use reqwest::Client;

    use super::*;

    fn read_http_request(stream: &mut std::net::TcpStream) -> (String, Vec<u8>) {
        let mut buf = Vec::new();
        let mut chunk = [0_u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0, "unexpected EOF while reading HTTP headers");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        while buf.len() < header_end + content_length {
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0, "unexpected EOF while reading HTTP body");
            buf.extend_from_slice(&chunk[..n]);
        }
        (
            headers,
            buf[header_end..header_end + content_length].to_vec(),
        )
    }

    fn write_http_response(stream: &mut std::net::TcpStream, status: &str, body: &str) {
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }

    #[test]
    fn jpeg_bytes_in_png_file_resolve_to_image_jpeg() {
        assert_eq!(
            resolve_upload_mime(Path::new("thumbnail.png"), b"\xFF\xD8\xFF\xE0\x00\x10JFIF"),
            "image/jpeg"
        );
        assert_eq!(
            resolve_upload_mime(Path::new("cover.jpg"), b"\x89PNG\r\n\x1a\n\x00\x00\x00\r"),
            "image/png"
        );
        assert_eq!(
            resolve_upload_mime(Path::new("cover.png"), b"RIFF\x24\x00\x00\x00WEBPVP8 "),
            "image/webp"
        );
        assert_eq!(
            resolve_upload_mime(Path::new("anim.png"), b"GIF89a\x01\x00\x01\x00"),
            "image/gif"
        );
        assert_eq!(
            resolve_upload_mime(
                Path::new("icon.svg"),
                b"<svg xmlns='http://www.w3.org/2000/svg'/>"
            ),
            "image/svg+xml"
        );
    }

    #[tokio::test]
    async fn upload_image_sends_sniffed_jpeg_content_type_for_png_filename() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("thumbnail.png");
        fs::write(
            &file_path,
            b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00\x01\x01\xFF\xD9",
        )
        .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let server_url = base_url.clone();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let captured_clone = Arc::clone(&captured);

        let server = std::thread::spawn(move || {
            let (mut presign_stream, _) = listener.accept().unwrap();
            let (headers, _) = read_http_request(&mut presign_stream);
            assert!(headers.starts_with("POST /uploads/presign "));
            let presign_resp = serde_json::json!({
                "url": format!("{server_url}/gcs-upload"),
                "fields": { "key": "uploads/cid-1" },
                "cid": "cid-1"
            })
            .to_string();
            write_http_response(&mut presign_stream, "200 OK", &presign_resp);

            let (mut upload_stream, _) = listener.accept().unwrap();
            let (upload_headers, upload_body) = read_http_request(&mut upload_stream);
            assert!(upload_headers.starts_with("POST /gcs-upload "));
            *captured_clone.lock().unwrap() = upload_body;
            write_http_response(&mut upload_stream, "204 No Content", "");

            let (mut confirm_stream, _) = listener.accept().unwrap();
            let (confirm_headers, _) = read_http_request(&mut confirm_stream);
            assert!(confirm_headers.starts_with("POST /uploads/cid-1/confirm "));
            write_http_response(&mut confirm_stream, "200 OK", "{}");
        });

        let client = Client::new();
        let cid = super::super::upload_image(&client, &base_url, &file_path)
            .await
            .unwrap();
        server.join().unwrap();

        assert_eq!(cid, "cid-1");
        let multipart = String::from_utf8_lossy(&captured.lock().unwrap()).into_owned();
        assert!(
            multipart.contains("name=\"Content-Type\"\r\n\r\nimage/jpeg"),
            "expected multipart Content-Type field to be image/jpeg, got:\n{multipart}"
        );
        assert!(
            !multipart.contains("image/png"),
            "expected no image/png content type in multipart payload, got:\n{multipart}"
        );
    }
}
