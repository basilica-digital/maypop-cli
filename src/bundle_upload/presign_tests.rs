use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
};

use super::*;

#[test]
fn collect_skips_server_functions_and_project_metadata_while_keeping_static_assets() {
    let root_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(root_dir.path().join("functions/lib")).unwrap();
    fs::write(
        root_dir.path().join("functions/score.ts"),
        b"export default () => 1;",
    )
    .unwrap();
    fs::write(root_dir.path().join("functions/tsconfig.json"), b"{}").unwrap();
    fs::write(root_dir.path().join("functions/lib/helper.ts"), b"x").unwrap();
    fs::write(root_dir.path().join("package.json"), b"{}").unwrap();
    fs::write(root_dir.path().join("package-lock.json"), b"{}").unwrap();
    fs::write(
        root_dir.path().join("pnpm-lock.yaml"),
        b"lockfileVersion: 9\n",
    )
    .unwrap();
    fs::write(root_dir.path().join("yarn.lock"), b"# yarn\n").unwrap();
    fs::write(root_dir.path().join("tsconfig.json"), b"{}").unwrap();

    fs::create_dir_all(root_dir.path().join("assets/functions")).unwrap();
    fs::create_dir_all(root_dir.path().join("data")).unwrap();
    fs::write(root_dir.path().join("index.html"), b"<h1>ok</h1>").unwrap();
    fs::write(
        root_dir.path().join("assets/functions/client.js"),
        b"export const ok = true;",
    )
    .unwrap();
    fs::write(root_dir.path().join("data/package.json"), b"{\"ok\":true}").unwrap();

    let root = BundleRoot::open(root_dir.path()).unwrap();
    let files = root.collect_files().unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f.manifest.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "assets/functions/client.js",
            "data/package.json",
            "index.html",
        ]
    );
}

#[tokio::test]
async fn upload_directory_presign_html_403_reports_the_route_without_the_page() {
    let root_dir = tempfile::tempdir().unwrap();
    fs::write(root_dir.path().join("index.html"), b"<html>ok</html>").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let html = "<!doctype html><title>403</title>403 Forbidden";
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0_u8; 4096];
        let n = stream.read(&mut buf).unwrap();
        let headers = String::from_utf8_lossy(&buf[..n]);
        assert!(headers.starts_with("POST /bundles/presign "));
        write!(
            stream,
            "HTTP/1.1 403 Forbidden\r\nContent-Type: text/html\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{html}",
            html.len()
        )
        .unwrap();
    });

    let err = upload_directory(
        &crate::http::client(),
        &base_url,
        root_dir.path(),
        "index.html",
        Routing::Spa,
    )
    .await
    .unwrap_err();
    server.join().unwrap();

    assert_eq!(
        format!("{err:#}"),
        "Maypop returned 403 Forbidden for POST /bundles/presign: the response was a web page, not a Maypop error"
    );
}
