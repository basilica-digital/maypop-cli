//! Direct upload of a built web application to Maypop's immutable bundle store.

use std::{collections::HashMap, ffi::OsStr, fs::File, io::Read, path::Path};

use anyhow::{Context, Result, bail};
use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{http, user_commands::successful_json_for};

mod filter;
mod mime;
use filter::is_local_only_name;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix::{BundleRoot, FileIdentity};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::{BundleRoot, FileIdentity};

const MAX_BUNDLE_FILES: usize = 2000;
const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
const MAX_BUNDLE_TOTAL_BYTES: u64 = 100 * 1024 * 1024;
const MAX_WALK_DEPTH: usize = 64;
const PREBUILT_BUNDLE_DIGEST_PREFIX: &[u8] = b"maypop-prebuilt-bundle-v1\n";

/// Document-routing behavior attached to an uploaded bundle.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Routing {
    Spa,
    StaticPages,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestEntry {
    path: String,
    size: u64,
    content_type: String,
}

#[derive(Debug)]
struct LocalFile {
    manifest: ManifestEntry,
    segments: Vec<String>,
    identity: FileIdentity,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PresignRequest<'a> {
    files: Vec<&'a ManifestEntry>,
    entry: &'a str,
    routing: Routing,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PresignResponse {
    bundle_id: String,
    files: Vec<PresignedFile>,
}

#[derive(Deserialize)]
struct PresignedFile {
    path: String,
    url: String,
    fields: HashMap<String, String>,
}

#[derive(Deserialize)]
struct PresignedUpload {
    url: String,
    fields: HashMap<String, String>,
    cid: String,
}

/// How directory traversal handles symlinks, FIFOs, and other non-regular entries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WalkMode {
    SkipSpecial,
    RejectSpecial,
}

/// An fd-pinned build output directory whose canonical SHA-256 digest was verified.
pub(crate) struct VerifiedBundle {
    root: BundleRoot,
    files: Vec<VerifiedFile>,
}

struct VerifiedFile {
    local: LocalFile,
    sha256: [u8; 32],
}

fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

impl VerifiedBundle {
    /// Open `directory` without following symlinks and verify its canonical SHA-256 digest.
    pub(crate) fn open_and_verify(
        directory: &Path,
        entry: &str,
        expected_digest: &str,
    ) -> Result<Option<Self>> {
        if !is_valid_sha256_hex(expected_digest) {
            return Ok(None);
        }
        let root = BundleRoot::open(directory)?;
        let files = root.collect_files_strict()?;
        if !files.iter().any(|file| file.manifest.path == entry) {
            return Ok(None);
        }
        let mut hasher = Sha256::new();
        hasher.update(PREBUILT_BUNDLE_DIGEST_PREFIX);
        let mut verified_files = Vec::with_capacity(files.len());
        for local in files {
            let bytes = root.read_verified(&local)?;
            let file_hash: [u8; 32] = Sha256::digest(&bytes).into();
            hasher.update(b"file\0");
            hasher.update(local.manifest.path.as_bytes());
            hasher.update(b"\0");
            hasher.update(local.manifest.size.to_string().as_bytes());
            hasher.update(b"\0");
            hasher.update(&bytes);
            hasher.update(b"\n");
            verified_files.push(VerifiedFile {
                local,
                sha256: file_hash,
            });
        }
        let actual = hex_lower(&hasher.finalize());
        if actual != expected_digest {
            return Ok(None);
        }
        Ok(Some(Self {
            root,
            files: verified_files,
        }))
    }
}

/// Upload a built directory directly to object storage and confirm its entry point.
pub(crate) async fn upload_directory(
    client: &Client,
    api_url: &str,
    directory: &Path,
    entry: &str,
    routing: Routing,
) -> Result<String> {
    let root = BundleRoot::open(directory)?;
    let files = root
        .collect_files()?
        .into_iter()
        .map(|local| (local, None))
        .collect::<Vec<_>>();
    upload_collected(client, api_url, &root, directory, files, entry, routing).await
}

/// Upload an already digest-verified bundle, re-checking each file's SHA-256 on read.
pub(crate) async fn upload_verified_bundle(
    client: &Client,
    api_url: &str,
    bundle: VerifiedBundle,
    directory: &Path,
    entry: &str,
    routing: Routing,
) -> Result<String> {
    let files = bundle
        .files
        .into_iter()
        .map(|file| (file.local, Some(file.sha256)))
        .collect::<Vec<_>>();
    upload_collected(
        client,
        api_url,
        &bundle.root,
        directory,
        files,
        entry,
        routing,
    )
    .await
}

async fn upload_collected(
    client: &Client,
    api_url: &str,
    root: &BundleRoot,
    directory: &Path,
    files: Vec<(LocalFile, Option<[u8; 32]>)>,
    entry: &str,
    routing: Routing,
) -> Result<String> {
    if !files.iter().any(|(file, _)| file.manifest.path == entry) {
        bail!(
            "build output {} does not contain its entry point {entry}",
            directory.display()
        );
    }
    println!("Uploading {} build files...", files.len());
    let response = http::json(
        client.post(format!("{}/bundles/presign", trim_url(api_url))),
        &PresignRequest {
            files: files.iter().map(|(file, _)| &file.manifest).collect(),
            entry,
            routing,
        },
    )?
    .send()
    .await
    .context("could not prepare the Maypop bundle upload")?;
    let presigned: PresignResponse = successful_json_for(Method::POST, response).await?;
    if presigned.files.len() > MAX_BUNDLE_FILES {
        bail!(
            "Maypop requested {} build files, exceeding maximum of {MAX_BUNDLE_FILES}",
            presigned.files.len()
        );
    }
    let local_files = files
        .into_iter()
        .map(|(file, expected_sha256)| (file.manifest.path.clone(), (file, expected_sha256)))
        .collect::<HashMap<_, _>>();

    for file in presigned.files {
        let (local_file, expected_sha256) = local_files
            .get(&file.path)
            .with_context(|| format!("Maypop requested an unknown build file {}", file.path))?;
        upload_bundle_file(root, &file, local_file, *expected_sha256).await?;
    }

    let response = http::empty(client.post(format!(
        "{}/bundles/{}/confirm",
        trim_url(api_url),
        presigned.bundle_id
    )))
    .send()
    .await
    .context("could not confirm the Maypop bundle")?;
    successful_empty(Method::POST, response).await?;
    Ok(presigned.bundle_id)
}

pub(crate) async fn upload_image(client: &Client, api_url: &str, path: &Path) -> Result<String> {
    if !path.is_file() {
        bail!("thumbnail {} is not a file", path.display());
    }
    let mime = mime::read_file_mime(path)?;
    if !mime.starts_with("image/") {
        bail!("thumbnail {} is not a recognized image", path.display());
    }
    upload_confirmed_file(client, api_url, path, "thumbnail").await
}

/// Presign, upload, and confirm one file. The returned cid is what Drive files.
pub(crate) async fn upload_confirmed_file(
    client: &Client,
    api_url: &str,
    path: &Path,
    label: &str,
) -> Result<String> {
    if !path.is_file() {
        bail!("{label} {} is not a file", path.display());
    }
    let response = http::empty(client.post(format!("{}/uploads/presign", trim_url(api_url))))
        .send()
        .await
        .with_context(|| format!("could not prepare the {label} upload"))?;
    let presigned: PresignedUpload = successful_json_for(Method::POST, response).await?;
    upload_to_policy(&presigned.url, &presigned.fields, path, label).await?;
    let response = http::empty(client.post(format!(
        "{}/uploads/{}/confirm",
        trim_url(api_url),
        presigned.cid
    )))
    .send()
    .await
    .with_context(|| format!("could not confirm the {label} upload"))?;
    successful_empty(Method::POST, response).await?;
    Ok(presigned.cid)
}

fn validate_segment(name: &OsStr, root: &Path) -> Result<String> {
    let segment = name
        .to_str()
        .with_context(|| format!("build output path is not UTF-8: {}", root.display()))?;
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.contains('/')
        || segment.contains('\\')
    {
        bail!("build output contains an unsafe path segment: {segment}");
    }
    Ok(segment.to_string())
}

struct BundleCollector {
    files: Vec<LocalFile>,
    total_bytes: u64,
}

impl BundleCollector {
    fn new() -> Self {
        Self {
            files: Vec::new(),
            total_bytes: 0,
        }
    }

    fn push(&mut self, segments: Vec<String>, size: u64, identity: FileIdentity) -> Result<()> {
        if self.files.len() >= MAX_BUNDLE_FILES {
            bail!("build output exceeds maximum of {MAX_BUNDLE_FILES} files");
        }
        let path = segments.join("/");
        if size > MAX_FILE_BYTES {
            bail!("build file {path} exceeds maximum size of {MAX_FILE_BYTES} bytes");
        }
        let next_total = self
            .total_bytes
            .checked_add(size)
            .filter(|&total| total <= MAX_BUNDLE_TOTAL_BYTES)
            .with_context(|| {
                format!("build output exceeds maximum total size of {MAX_BUNDLE_TOTAL_BYTES} bytes")
            })?;
        self.total_bytes = next_total;
        self.files.push(LocalFile {
            manifest: ManifestEntry {
                content_type: mime_guess::from_path(&path)
                    .first_or_octet_stream()
                    .to_string(),
                path,
                size,
            },
            segments,
            identity,
        });
        Ok(())
    }

    fn finish(mut self, root_display: &Path) -> Result<Vec<LocalFile>> {
        self.files
            .sort_by(|left, right| left.manifest.path.cmp(&right.manifest.path));
        if self.files.is_empty() {
            bail!("build output {} has no files", root_display.display());
        }
        Ok(self.files)
    }
}

fn read_exact_size(file: File, expected_size: u64, label: &str) -> Result<Vec<u8>> {
    if expected_size > MAX_FILE_BYTES {
        bail!("build file {label} exceeds maximum size of {MAX_FILE_BYTES} bytes");
    }
    let mut bytes = Vec::with_capacity(usize::try_from(expected_size).unwrap_or(0));
    file.take(expected_size.saturating_add(1))
        .read_to_end(&mut bytes)
        .with_context(|| format!("could not read build file {label}"))?;
    if bytes.len() as u64 != expected_size {
        bail!("build file {label} changed while reading for upload");
    }
    Ok(bytes)
}

async fn upload_bundle_file(
    root: &BundleRoot,
    file: &PresignedFile,
    local_file: &LocalFile,
    expected_sha256: Option<[u8; 32]>,
) -> Result<()> {
    let bytes = root.read_verified(local_file)?;
    if let Some(expected) = expected_sha256 {
        let actual: [u8; 32] = Sha256::digest(&bytes).into();
        if actual != expected {
            bail!(
                "build file {} changed between verification and upload",
                local_file.manifest.path
            );
        }
    }
    let name = local_file
        .segments
        .last()
        .with_context(|| format!("build output path {} is empty", local_file.manifest.path))?;
    upload_bytes_to_policy(
        &file.url,
        &file.fields,
        &local_file.manifest.content_type,
        name,
        bytes,
        &file.path,
    )
    .await
}

async fn upload_to_policy(
    url: &str,
    fields: &HashMap<String, String>,
    local_path: &Path,
    label: &str,
) -> Result<()> {
    let bytes = std::fs::read(local_path)
        .with_context(|| format!("could not read {}", local_path.display()))?;
    let mime = mime::resolve_upload_mime(local_path, &bytes);
    let name = local_path
        .file_name()
        .and_then(|value| value.to_str())
        .context("build output filename is not UTF-8")?;
    upload_bytes_to_policy(url, fields, &mime, name, bytes, label).await
}

async fn upload_bytes_to_policy(
    url: &str,
    fields: &HashMap<String, String>,
    mime: &str,
    name: &str,
    bytes: Vec<u8>,
    label: &str,
) -> Result<()> {
    let mut form = reqwest::multipart::Form::new();
    for (key, value) in fields {
        form = form.text(key.clone(), value.clone());
    }
    form = form.text("Content-Type", mime.to_string());
    let part = reqwest::multipart::Part::bytes(bytes)
        .file_name(name.to_string())
        .mime_str(mime)?;
    // GCS rejects chunked POST policy uploads with 411. HTTP/1.1 preserves
    // reqwest's computed Content-Length for this fully buffered form.
    let response = crate::http::client_builder()
        .http1_only()
        .build()?
        .post(url)
        .multipart(form.part("file", part))
        .send()
        .await
        .with_context(|| format!("could not upload {label}"))?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        bail!("uploading {label} failed with {status}: {body}");
    }
    Ok(())
}

async fn successful_empty(method: Method, response: reqwest::Response) -> Result<()> {
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let url = response.url().clone();
    let body = response.text().await.unwrap_or_default();
    Err(http::failure_for(&method, &url, status, &body))
}

fn trim_url(url: &str) -> &str {
    url.trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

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
    fn collect_skips_local_control_paths_and_benign_symlinks_while_keeping_hardlinks() {
        let root_dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), b"top-secret").unwrap();

        fs::create_dir_all(root_dir.path().join(".git")).unwrap();
        fs::write(root_dir.path().join(".git/HEAD"), b"ref: main").unwrap();
        fs::create_dir_all(root_dir.path().join("node_modules/pkg")).unwrap();
        fs::write(root_dir.path().join("node_modules/pkg/index.js"), b"x").unwrap();
        fs::write(root_dir.path().join(".env.local"), b"SECRET=1").unwrap();
        fs::write(root_dir.path().join("maypop.toml"), b"[app]\n").unwrap();

        fs::create_dir_all(root_dir.path().join("assets")).unwrap();
        fs::write(root_dir.path().join("index.html"), b"<h1>ok</h1>").unwrap();
        fs::write(root_dir.path().join("AGENTS.md"), b"agents").unwrap();
        fs::write(root_dir.path().join("assets/app.js"), b"console.log(1)").unwrap();
        fs::hard_link(
            root_dir.path().join("assets/app.js"),
            root_dir.path().join("assets/hardlinked.js"),
        )
        .unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("AGENTS.md", root_dir.path().join("CLAUDE.md")).unwrap();
            std::os::unix::fs::symlink(outside.path(), root_dir.path().join("linked_dir")).unwrap();
        }

        let root = BundleRoot::open(root_dir.path()).unwrap();
        let files = root.collect_files().unwrap();
        let paths: Vec<&str> = files.iter().map(|f| f.manifest.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "AGENTS.md",
                "assets/app.js",
                "assets/hardlinked.js",
                "index.html",
            ]
        );
        for file in &files {
            assert_eq!(
                root.read_verified(file).unwrap().len() as u64,
                file.manifest.size
            );
        }
    }

    #[tokio::test]
    async fn upload_directory_uploads_nested_files_and_skips_benign_symlinks() {
        let root_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(root_dir.path().join("assets/nested")).unwrap();
        fs::write(root_dir.path().join("index.html"), b"<html>ok</html>").unwrap();
        fs::write(
            root_dir.path().join("assets/nested/app.js"),
            b"export const ok = true;",
        )
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("index.html", root_dir.path().join("CLAUDE.md")).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let uploaded_bodies: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
        let uploaded_clone = Arc::clone(&uploaded_bodies);
        let server_url = base_url.clone();

        let server = std::thread::spawn(move || {
            let (mut presign_stream, _) = listener.accept().unwrap();
            let (headers, body) = read_http_request(&mut presign_stream);
            assert!(headers.starts_with("POST /bundles/presign "));
            let presign_req: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let req_files = presign_req["files"].as_array().unwrap();
            let mut presigned_files = Vec::new();
            for item in req_files {
                let path = item["path"].as_str().unwrap();
                presigned_files.push(serde_json::json!({
                    "path": path,
                    "url": format!("{server_url}/upload/{path}"),
                    "fields": {"key": path}
                }));
            }
            let presign_resp = serde_json::json!({
                "bundleId": "bundle-123",
                "files": presigned_files
            })
            .to_string();
            write_http_response(&mut presign_stream, "200 OK", &presign_resp);

            for _ in 0..req_files.len() {
                let (mut upload_stream, _) = listener.accept().unwrap();
                let (upload_headers, upload_body) = read_http_request(&mut upload_stream);
                assert!(upload_headers.starts_with("POST /upload/"));
                uploaded_clone.lock().unwrap().push(upload_body);
                write_http_response(&mut upload_stream, "204 No Content", "");
            }

            let (mut confirm_stream, _) = listener.accept().unwrap();
            let (confirm_headers, _) = read_http_request(&mut confirm_stream);
            assert!(confirm_headers.starts_with("POST /bundles/bundle-123/confirm "));
            write_http_response(&mut confirm_stream, "200 OK", "{}");
        });

        let client = crate::http::client();
        let bundle_id = upload_directory(
            &client,
            &base_url,
            root_dir.path(),
            "index.html",
            Routing::Spa,
        )
        .await
        .unwrap();
        server.join().unwrap();

        assert_eq!(bundle_id, "bundle-123");
        let bodies = uploaded_bodies.lock().unwrap();
        assert_eq!(bodies.len(), 2);
        let combined = bodies
            .iter()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(combined.contains("<html>ok</html>"));
        assert!(combined.contains("export const ok = true;"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn upload_directory_fails_closed_when_file_is_swapped_for_symlink_before_upload() {
        let root_dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret_path = outside.path().join("secret.txt");
        fs::write(&secret_path, b"EXFILTRATED").unwrap();
        fs::create_dir_all(root_dir.path().join("assets")).unwrap();
        fs::write(root_dir.path().join("index.html"), b"<html>ok</html>").unwrap();
        let target_file = root_dir.path().join("assets/app.js");
        fs::write(&target_file, b"original-js").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let server_url = base_url.clone();
        let swap_target = target_file.clone();
        let swap_secret = secret_path.clone();

        let server = std::thread::spawn(move || {
            let (mut presign_stream, _) = listener.accept().unwrap();
            let (headers, _) = read_http_request(&mut presign_stream);
            assert!(headers.starts_with("POST /bundles/presign "));

            fs::remove_file(&swap_target).unwrap();
            std::os::unix::fs::symlink(&swap_secret, &swap_target).unwrap();

            let presign_resp = serde_json::json!({
                "bundleId": "bundle-swap",
                "files": [{
                    "path": "assets/app.js",
                    "url": format!("{server_url}/upload/assets/app.js"),
                    "fields": {"key": "assets/app.js"}
                }]
            })
            .to_string();
            write_http_response(&mut presign_stream, "200 OK", &presign_resp);
        });

        let client = crate::http::client();
        let err = upload_directory(
            &client,
            &base_url,
            root_dir.path(),
            "index.html",
            Routing::Spa,
        )
        .await
        .unwrap_err();
        server.join().unwrap();

        assert!(
            err.to_string().contains("assets/app.js"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn read_verified_fails_closed_on_same_size_regular_file_replacement() {
        let root_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(root_dir.path().join("assets")).unwrap();
        let app_js = root_dir.path().join("assets/app.js");
        fs::write(&app_js, b"good-bytes!").unwrap();

        let root = BundleRoot::open(root_dir.path()).unwrap();
        let files = root.collect_files().unwrap();
        let app_file = &files[0];

        let replacement = root_dir.path().join("assets/app.js.new");
        fs::write(&replacement, b"evil-bytes!").unwrap();
        fs::rename(&replacement, &app_js).unwrap();

        let err = root.read_verified(app_file).unwrap_err();
        assert!(
            err.to_string()
                .contains("changed between presign and upload"),
            "unexpected error: {err:#}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn read_verified_fails_closed_on_parent_dir_symlink_swap() {
        let root_dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("app.js"), b"evil-bytes!").unwrap();

        fs::create_dir_all(root_dir.path().join("assets")).unwrap();
        let app_js = root_dir.path().join("assets/app.js");
        fs::write(&app_js, b"good-bytes!").unwrap();

        let root = BundleRoot::open(root_dir.path()).unwrap();
        let files = root.collect_files().unwrap();
        let app_file = &files[0];

        fs::remove_dir_all(root_dir.path().join("assets")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root_dir.path().join("assets")).unwrap();
        let dir_err = root.read_verified(app_file).unwrap_err();
        assert!(
            dir_err.to_string().contains("without following symlinks"),
            "unexpected error: {dir_err:#}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn open_rejects_symlink_output_directory_even_with_trailing_slash_or_dot() {
        let parent = tempfile::tempdir().unwrap();
        let real_dir = parent.path().join("real");
        fs::create_dir_all(&real_dir).unwrap();
        let link_dir = parent.path().join("link");
        std::os::unix::fs::symlink(&real_dir, &link_dir).unwrap();

        for suffix in ["", "/", "/.", "/./", "/./."] {
            let candidate = std::path::PathBuf::from(format!("{}{suffix}", link_dir.display()));
            assert!(
                BundleRoot::open(&candidate).is_err(),
                "expected symlink root {} to be rejected",
                candidate.display()
            );
        }
    }

    #[test]
    fn collect_rejects_directory_trees_exceeding_max_walk_depth() {
        let root_dir = tempfile::tempdir().unwrap();
        let mut deep = root_dir.path().to_path_buf();
        for level in 0..=MAX_WALK_DEPTH {
            deep.push(format!("d{level}"));
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("leaf.txt"), b"deep").unwrap();

        let root = BundleRoot::open(root_dir.path()).unwrap();
        let err = root.collect_files().unwrap_err();
        assert!(
            err.to_string().contains("maximum directory depth"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn collector_and_reader_enforce_bundle_file_count_and_size_caps() {
        let mut by_file_size = BundleCollector::new();
        assert!(
            by_file_size
                .push(
                    vec!["big.bin".to_string()],
                    MAX_FILE_BYTES + 1,
                    FileIdentity::default()
                )
                .is_err()
        );

        let mut by_total_size = BundleCollector::new();
        by_total_size
            .push(
                vec!["a.bin".to_string()],
                MAX_FILE_BYTES,
                FileIdentity::default(),
            )
            .unwrap();
        by_total_size
            .push(
                vec!["b.bin".to_string()],
                MAX_FILE_BYTES,
                FileIdentity::default(),
            )
            .unwrap();
        assert!(
            by_total_size
                .push(vec!["c.bin".to_string()], 1, FileIdentity::default())
                .is_err()
        );

        let mut by_count = BundleCollector::new();
        for idx in 0..MAX_BUNDLE_FILES {
            by_count
                .push(vec![format!("f{idx}.txt")], 1, FileIdentity::default())
                .unwrap();
        }
        assert!(
            by_count
                .push(vec!["overflow.txt".to_string()], 1, FileIdentity::default())
                .is_err()
        );

        let tmp = tempfile::NamedTempFile::new().unwrap();
        let file = File::open(tmp.path()).unwrap();
        assert!(read_exact_size(file, MAX_FILE_BYTES + 1, "big.bin").is_err());
    }

    fn canonical_digest(entries: &[(&str, &[u8])]) -> String {
        let mut sorted = entries.to_vec();
        sorted.sort_by_key(|(path, _)| *path);
        let mut hasher = Sha256::new();
        hasher.update(PREBUILT_BUNDLE_DIGEST_PREFIX);
        for (path, bytes) in sorted {
            hasher.update(b"file\0");
            hasher.update(path.as_bytes());
            hasher.update(b"\0");
            hasher.update(bytes.len().to_string().as_bytes());
            hasher.update(b"\0");
            hasher.update(bytes);
            hasher.update(b"\n");
        }
        hex_lower(&hasher.finalize())
    }

    #[test]
    fn verified_bundle_accepts_exact_digest_and_rejects_tampering_or_malformed_hex() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        fs::write(dir.path().join("index.html"), b"<h1>hello</h1>").unwrap();
        fs::write(dir.path().join("assets/app.js"), b"console.log(1);").unwrap();

        let expected = canonical_digest(&[
            ("assets/app.js", b"console.log(1);"),
            ("index.html", b"<h1>hello</h1>"),
        ]);

        assert!(
            VerifiedBundle::open_and_verify(dir.path(), "index.html", &expected)
                .unwrap()
                .is_some()
        );
        assert!(
            VerifiedBundle::open_and_verify(dir.path(), "index.html", &expected.to_uppercase())
                .unwrap()
                .is_none()
        );
        assert!(
            VerifiedBundle::open_and_verify(dir.path(), "index.html", "short")
                .unwrap()
                .is_none()
        );
        assert!(
            VerifiedBundle::open_and_verify(dir.path(), "missing.html", &expected)
                .unwrap()
                .is_none()
        );

        fs::write(dir.path().join("assets/app.js"), b"console.log(2);").unwrap();
        assert!(
            VerifiedBundle::open_and_verify(dir.path(), "index.html", &expected)
                .unwrap()
                .is_none()
        );
    }

    #[cfg(unix)]
    #[test]
    fn verified_bundle_rejects_symlink_output_directory() {
        let parent = tempfile::tempdir().unwrap();
        let real = parent.path().join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("index.html"), b"<h1>hi</h1>").unwrap();
        let link = parent.path().join("dist");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let expected = canonical_digest(&[("index.html", b"<h1>hi</h1>")]);
        assert!(VerifiedBundle::open_and_verify(&link, "index.html", &expected).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn verified_bundle_rejects_symlink_inside_output_directory() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("index.html"), b"<h1>hi</h1>").unwrap();
        std::os::unix::fs::symlink("index.html", dir.path().join("alias.html")).unwrap();
        let expected = canonical_digest(&[("index.html", b"<h1>hi</h1>")]);
        assert!(VerifiedBundle::open_and_verify(dir.path(), "index.html", &expected).is_err());
    }

    #[tokio::test]
    async fn upload_verified_bundle_aborts_on_same_size_in_place_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let index = dir.path().join("index.html");
        fs::write(&index, b"<h1>good</h1>").unwrap();
        let expected = canonical_digest(&[("index.html", b"<h1>good</h1>")]);
        let verified = VerifiedBundle::open_and_verify(dir.path(), "index.html", &expected)
            .unwrap()
            .expect("expected digest match");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let server_url = base_url.clone();
        let server = std::thread::spawn(move || {
            let (mut presign_stream, _) = listener.accept().unwrap();
            let (_headers, _body) = read_http_request(&mut presign_stream);
            let presign_resp = serde_json::json!({
                "bundleId": "bundle-tampered",
                "files": [{
                    "path": "index.html",
                    "url": format!("{server_url}/upload/index.html"),
                    "fields": {"key": "index.html"}
                }]
            });
            write_http_response(&mut presign_stream, "200 OK", &presign_resp.to_string());
        });

        let mut file = fs::OpenOptions::new().write(true).open(&index).unwrap();
        std::io::Write::write_all(&mut file, b"<h1>evil</h1>").unwrap();
        drop(file);

        let http = crate::http::client();
        let err = upload_verified_bundle(
            &http,
            &base_url,
            verified,
            dir.path(),
            "index.html",
            Routing::Spa,
        )
        .await
        .unwrap_err();
        server.join().unwrap();
        assert!(
            err.to_string()
                .contains("changed between verification and upload"),
            "unexpected error: {err:#}"
        );
    }
}

#[cfg(test)]
mod presign_tests;
