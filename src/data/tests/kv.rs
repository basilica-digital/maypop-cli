use super::*;

/// Guards a dry run sending the PUT, and `--yes` leaving the stored value unchanged.
#[tokio::test]
async fn kv_set_dry_run_does_not_write_and_yes_does() {
    let (api, hits) = serve(|hit| {
        if hit.method == "GET" && hit.target.contains("key=fresh") {
            return (404, r#"{"code":"not_found"}"#.into());
        }
        if hit.method == "GET" {
            return (200, entry("green"));
        }
        if hit.method == "PUT" {
            return (200, entry("blue"));
        }
        (500, "unexpected".into())
    });
    let session = session(&api);

    let dry = kv_set(&session, false, "theme", r#"{"color":"blue"}"#, false)
        .await
        .unwrap();
    match dry {
        KvSetOutcome::DryRun {
            new_entry: false,
            old_value,
            new_value,
        } => {
            assert_eq!(old_value.unwrap()["color"], "green");
            assert_eq!(new_value["color"], "blue");
        }
        other => panic!("dry run applied the write: {other:?}"),
    }
    assert_eq!(
        paths(&hits),
        vec![
            format!("GET /apps/{APP}/data/kv?limit=1"),
            format!("GET /apps/{APP}/data/kv/entry?key=theme"),
        ]
    );

    hits.lock().unwrap().clear();
    let file = std::env::temp_dir().join(format!("maypop-kv-{}.json", uuid::Uuid::new_v4()));
    std::fs::write(&file, r#"{"color":"blue"}"#).unwrap();
    let fresh = kv_set(
        &session,
        false,
        "fresh",
        &format!("@{}", file.display()),
        false,
    )
    .await
    .unwrap();
    let _ = std::fs::remove_file(&file);
    assert!(matches!(
        fresh,
        KvSetOutcome::DryRun {
            new_entry: true,
            old_value: None,
            ..
        }
    ));
    assert_eq!(
        paths(&hits),
        vec![
            format!("GET /apps/{APP}/data/kv?limit=1"),
            format!("GET /apps/{APP}/data/kv/entry?key=fresh"),
        ]
    );

    hits.lock().unwrap().clear();
    let applied = kv_set(&session, false, "theme", r#"{"color":"blue"}"#, true)
        .await
        .unwrap();
    assert!(matches!(applied, KvSetOutcome::Applied(_)));
    let recorded = hits.lock().unwrap();
    assert_eq!(recorded.len(), 2, "yes checks the app, then writes");
    assert_eq!(recorded[0].target, format!("/apps/{APP}/data/kv?limit=1"));
    assert_eq!(recorded[1].method, "PUT");
    let body: Value = serde_json::from_slice(&recorded[1].body).unwrap();
    assert_eq!(body, json!({ "value": { "color": "blue" } }));
}

/// Guards a dry run treating an app this account cannot see as a new KV entry.
#[tokio::test]
async fn kv_set_dry_run_on_an_invisible_app_is_not_a_new_entry() {
    let (api, hits) = serve(|hit| {
        if hit.method == "GET" && hit.target.contains("/data/kv?") {
            (404, r#"{"code":"not_found"}"#.into())
        } else {
            (500, format!("unexpected {} {}", hit.method, hit.target))
        }
    });
    let session = session(&api);
    let error = kv_set(&session, false, "theme", "{}", false)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), APP_UNAVAILABLE);
    assert!(
        paths(&hits).iter().all(|hit| hit.starts_with("GET ")),
        "a dry run must not write: {}",
        paths(&hits).join(", ")
    );
}

/// Guards kv set describing a rejected create as a missing key.
#[tokio::test]
async fn kv_set_put_404_names_the_app_and_not_the_key() {
    let (api, _) = serve(|hit| match hit.method.as_str() {
        "GET" => (200, r#"{"entries":[]}"#.into()),
        "PUT" => (404, r#"{"code":"not_found"}"#.into()),
        _ => (500, "unexpected".into()),
    });
    let session = session(&api);
    let error = kv_set(&session, false, "theme", "{}", true)
        .await
        .unwrap_err();
    let text = error.to_string();
    assert_eq!(text, APP_UNAVAILABLE);
    assert!(!text.contains("KV entry"), "{text}");
}

/// Guards `--yes` on delete being ignored, and a dry run sending DELETE.
#[tokio::test]
async fn kv_rm_dry_run_does_not_delete_and_yes_does() {
    let (api, hits) = serve(|hit| match hit.method.as_str() {
        "GET" => (200, entry("green")),
        "DELETE" => (204, String::new()),
        _ => (500, "unexpected".into()),
    });
    let session = session(&api);

    let dry = kv_rm(&session, false, "theme", false).await.unwrap();
    assert!(matches!(dry, KvRemoveOutcome::DryRun(_)));
    let dry_paths = paths(&hits);
    assert_eq!(dry_paths.len(), 2);
    assert!(dry_paths.iter().all(|hit| hit.starts_with("GET ")));

    hits.lock().unwrap().clear();
    let applied = kv_rm(&session, false, "theme", true).await.unwrap();
    assert!(matches!(applied, KvRemoveOutcome::Applied));
    let recorded = paths(&hits);
    assert_eq!(recorded.len(), 3);
    assert!(recorded[0].contains("/data/kv?limit=1"));
    assert!(recorded[1].contains("key=theme"));
    assert!(recorded[2].starts_with("DELETE "));
    assert!(recorded[2].contains("key=theme"));
}

/// Guards the next page being fetched without the cursor from the previous page.
#[tokio::test]
async fn kv_list_sends_the_cursor_for_the_next_page() {
    let (api, hits) = serve(|hit| {
        if hit.target.contains("cursor=a") {
            (
                200,
                r#"{"entries":[{"key":"b","size":1,"authorPseudonymousMemberId":"00000000-0000-0000-0000-000000000002","updatedAt":"2026-01-02T00:00:00Z"}]}"#
                    .into(),
            )
        } else {
            (
                200,
                r#"{"entries":[{"key":"a","size":1,"authorPseudonymousMemberId":"00000000-0000-0000-0000-000000000002","updatedAt":"2026-01-01T00:00:00Z"}],"nextCursor":"a"}"#
                    .into(),
            )
        }
    });
    let session = session(&api);
    let first = kv_ls(&session, true, Some("p"), Some(1), None)
        .await
        .unwrap();
    assert_eq!(first["nextCursor"], "a");
    let cursor = first["nextCursor"].as_str().unwrap();
    let second = kv_ls(&session, true, Some("p"), Some(1), Some(cursor))
        .await
        .unwrap();
    assert!(second.get("nextCursor").is_none());
    assert_eq!(second["entries"][0]["key"], "b");

    let recorded = paths(&hits);
    assert_eq!(recorded.len(), 2, "the command requests one page at a time");
    assert!(recorded[0].contains("prefix=p"));
    assert!(recorded[0].contains("limit=1"));
    assert!(!recorded[0].contains("cursor="));
    assert!(recorded[1].contains("prefix=p"));
    assert!(recorded[1].contains("cursor=a"));
    assert!(recorded.iter().all(|hit| hit.starts_with("GET ")));
}
