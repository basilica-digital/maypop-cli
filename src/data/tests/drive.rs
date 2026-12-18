use super::*;

/// Guards drive put uploading or filing before `--yes`, and `--yes` filing an unconfirmed cid.
#[tokio::test]
async fn drive_put_dry_run_does_not_upload_and_yes_files_the_confirmed_cid() {
    let (api, hits) = serve_drive();
    let session = session(&api);
    let file = std::env::temp_dir().join(format!("maypop-drive-{}", uuid::Uuid::new_v4()));
    std::fs::write(&file, b"hello").unwrap();

    let dry = drive_put(&session, false, &file, Some("notes/hello.txt"), false)
        .await
        .unwrap();
    match dry {
        DrivePutOutcome::DryRun {
            name,
            bytes: 5,
            existing_count: 1,
            newest: Some(newest),
        } => {
            assert_eq!(name, "notes/hello.txt");
            assert_eq!(newest["size"], 4);
            assert!(newest.get("url").is_none(), "{newest}");
        }
        other => panic!("dry run filed the upload: {other:?}"),
    }
    assert_eq!(paths(&hits).len(), 1);
    assert!(paths(&hits)[0].starts_with("GET "));
    assert!(paths(&hits)[0].contains("prefix="));
    assert!(!paths(&hits)[0].contains("/uploads"));
    assert!(!paths(&hits)[0].contains("/drive/file"));

    hits.lock().unwrap().clear();
    let applied = drive_put(&session, false, &file, Some("notes/hello.txt"), true)
        .await
        .unwrap();
    let _ = std::fs::remove_file(&file);
    assert!(matches!(applied, DrivePutOutcome::Applied(_)));
    let recorded = hits.lock().unwrap();
    let targets: Vec<&str> = recorded.iter().map(|hit| hit.target.as_str()).collect();
    assert!(
        targets
            .iter()
            .any(|target| target.starts_with("/uploads/presign")),
        "yes confirms an upload: {targets:?}"
    );
    assert!(
        targets.contains(&"/gcs"),
        "yes uploads the bytes: {targets:?}"
    );
    assert!(
        targets.contains(&"/uploads/cid-1/confirm"),
        "yes confirms the cid before filing: {targets:?}"
    );
    let presign_at = recorded
        .iter()
        .position(|hit| hit.target.starts_with("/uploads/presign"))
        .expect("yes confirms an upload");
    let probe_at = recorded
        .iter()
        .position(|hit| {
            hit.method == "PUT"
                && hit
                    .body
                    .windows(WRITE_PROBE_CID.len())
                    .any(|window| window == WRITE_PROBE_CID.as_bytes())
        })
        .expect("yes checks the credential before uploading");
    assert!(
        probe_at < presign_at,
        "the write check runs before the upload"
    );
    let filed = recorded
        .iter()
        .rev()
        .find(|hit| hit.method == "PUT")
        .expect("yes files the drive name");
    let body: Value = serde_json::from_slice(&filed.body).unwrap();
    assert_eq!(body, json!({ "name": "notes/hello.txt", "cid": "cid-1" }));
}

/// Guards drive put uploading when the app is invisible or the credential is read-only.
#[tokio::test]
async fn drive_put_does_not_upload_when_the_write_will_fail() {
    let file = std::env::temp_dir().join(format!("maypop-drive-{}", uuid::Uuid::new_v4()));
    std::fs::write(&file, b"hello").unwrap();

    let (api, hits) = serve(|hit| {
        if hit.method == "GET" {
            (404, r#"{"code":"not_found"}"#.into())
        } else {
            (500, format!("unexpected {} {}", hit.method, hit.target))
        }
    });
    let invisible = drive_put(&session(&api), false, &file, Some("notes/hello.txt"), true)
        .await
        .unwrap_err();
    assert_eq!(invisible.to_string(), APP_UNAVAILABLE);
    assert!(
        paths(&hits).iter().all(|hit| !hit.starts_with("POST ")),
        "an invisible app must not be uploaded: {}",
        paths(&hits).join(", ")
    );

    let (api, hits) = serve(|hit| match hit.method.as_str() {
        "GET" => (200, r#"{"files":[]}"#.into()),
        "PUT" => (403, r#"{"code":"forbidden"}"#.into()),
        _ => (500, format!("unexpected {} {}", hit.method, hit.target)),
    });
    let readonly = drive_put(&session(&api), false, &file, Some("notes/hello.txt"), true)
        .await
        .unwrap_err();
    assert_eq!(readonly.to_string(), FORBIDDEN);
    assert!(
        paths(&hits).iter().all(|hit| !hit.starts_with("POST ")),
        "a read-only credential must not confirm an upload: {}",
        paths(&hits).join(", ")
    );
    let _ = std::fs::remove_file(&file);
}

/// Guards a rejected filing dropping the confirmed upload's cid.
#[tokio::test]
async fn drive_put_names_the_cid_when_filing_fails() {
    let (api, hits) = serve_drive_filing_rejected();
    let session = session(&api);
    let file = std::env::temp_dir().join(format!("maypop-drive-{}", uuid::Uuid::new_v4()));
    std::fs::write(&file, b"hello").unwrap();
    let error = drive_put(&session, false, &file, Some("notes/hello.txt"), true)
        .await
        .unwrap_err();
    let _ = std::fs::remove_file(&file);
    let text = format!("{error:#}");
    assert!(
        text.contains("uploaded cid-1 but could not file it"),
        "{text}"
    );
    assert!(text.contains(FORBIDDEN), "{text}");
    assert!(
        paths(&hits)
            .iter()
            .any(|hit| hit.starts_with("POST /uploads/presign"))
    );
}

/// Guards drive rm previewing only the newest row when several live rows share the name.
#[tokio::test]
async fn drive_rm_dry_run_counts_every_row_with_the_name() {
    let (api, hits) = serve(|hit| {
        if hit.method == "DELETE" {
            return (204, String::new());
        }
        if hit.target.contains("cursor=page-2") {
            return (
                200,
                r#"{"files":[
                    {"name":"notes/hello.txt","size":9,"mimeType":"text/plain","authorPseudonymousMemberId":"00000000-0000-0000-0000-000000000002","createdAt":"2026-01-03T00:00:00Z","url":"http://127.0.0.1:9/signed?X-Goog-Signature=secret"},
                    {"name":"notes/hello.txt.bak","size":1,"mimeType":"text/plain","authorPseudonymousMemberId":"00000000-0000-0000-0000-000000000002","createdAt":"2026-01-04T00:00:00Z"}
                ]}"#.into(),
            );
        }
        (
            200,
            r#"{"files":[
                {"name":"notes/hello.txt","size":4,"mimeType":"text/plain","authorPseudonymousMemberId":"00000000-0000-0000-0000-000000000002","createdAt":"2026-01-01T00:00:00Z","url":"http://127.0.0.1:9/signed?X-Goog-Signature=secret"}
            ],"nextCursor":"page-2"}"#.into(),
        )
    });
    let session = session(&api);
    let dry = drive_rm(&session, false, "notes/hello.txt", false)
        .await
        .unwrap();
    match dry {
        DriveRemoveOutcome::DryRun(files) => {
            assert_eq!(files.len(), 2);
            assert!(files.iter().all(|file| file.get("url").is_none()));
            assert!(files.iter().all(|file| file["name"] == "notes/hello.txt"));
        }
        other => panic!("dry run deleted the files: {other:?}"),
    }
    let recorded = paths(&hits);
    assert_eq!(
        recorded.len(),
        2,
        "the preview reads every page and does not delete"
    );
    assert!(recorded.iter().all(|hit| hit.starts_with("GET ")));
    assert!(recorded[1].contains("cursor=page-2"));

    hits.lock().unwrap().clear();
    let applied = drive_rm(&session, false, "notes/hello.txt", true)
        .await
        .unwrap();
    assert!(matches!(applied, DriveRemoveOutcome::Applied { count: 2 }));
    assert!(paths(&hits).last().unwrap().starts_with("DELETE "));
}

/// Guards a failed download printing the signed URL, signature included.
#[tokio::test]
async fn download_error_omits_the_signed_url() {
    let url = "http://127.0.0.1:9/object?X-Goog-Signature=secret-signature";
    let error = download_drive_bytes(url).await.unwrap_err();
    let text = format!("{error:#}");
    assert!(!text.contains("secret-signature"), "{text}");
    assert!(!text.contains("X-Goog-Signature"), "{text}");
}

/// Guards a raw 403, and a 404 that does not say what is missing.
#[tokio::test]
async fn forbidden_and_missing_explain_who_can_write_and_what_is_absent() {
    let (api, _) = serve(|hit| {
        if hit.target.contains("key=missing") {
            (404, r#"{"code":"not_found"}"#.into())
        } else {
            (403, r#"{"code":"forbidden"}"#.into())
        }
    });
    let session = session(&api);
    let forbidden = kv_ls(&session, false, None, None, None).await.unwrap_err();
    assert_eq!(forbidden.to_string(), FORBIDDEN);
    let missing = kv_get(&session, false, "missing").await.unwrap_err();
    assert_eq!(
        missing.to_string(),
        "KV entry `missing` was not found. An account the app grants nothing also gets 404."
    );
}
