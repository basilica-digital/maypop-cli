use super::*;

pub(super) fn resource(session: &Session, suffix: &str) -> String {
    format!(
        "{}/apps/{}/data/{suffix}",
        trim_url(&session.api_url),
        session.app_id
    )
}

fn trim_url(url: &str) -> &str {
    url.trim_end_matches('/')
}

pub(super) async fn require_kv(session: &Session, key: &str) -> Result<Value> {
    require_key(key)?;
    read_kv(session, key)
        .await?
        .with_context(|| kv_missing(key))
}

pub(super) async fn read_kv(session: &Session, key: &str) -> Result<Option<Value>> {
    get_optional(
        session
            .http
            .get(resource(session, "kv/entry"))
            .query(&[("key", key)]),
    )
    .await
}

pub(super) async fn mutate_kv(
    session: &Session,
    key: &str,
    value: Option<&Value>,
) -> Result<Value> {
    let url = resource(session, "kv/entry");
    // A set creates the key, so a 404 is the app or the store, not the key.
    let (request, not_found) = match value {
        Some(value) => (
            http::json(
                session.http.put(&url).query(&[("key", key)]),
                &json!({ "value": value }),
            )?,
            APP_UNAVAILABLE.to_string(),
        ),
        None => (
            http::empty(session.http.delete(&url).query(&[("key", key)])),
            kv_missing(key),
        ),
    };
    get_json(request, &not_found).await
}

fn kv_missing(key: &str) -> String {
    format!("KV entry `{key}` was not found. An account the app grants nothing also gets 404.")
}

pub(super) async fn require_drive(session: &Session, name: &str) -> Result<Value> {
    require_drive_name(name)?;
    read_drive(session, name)
        .await?
        .with_context(|| drive_missing(name))
}

async fn read_drive(session: &Session, name: &str) -> Result<Option<Value>> {
    get_optional(
        session
            .http
            .get(resource(session, "drive/file"))
            .query(&[("name", name)]),
    )
    .await
}

pub(super) async fn put_drive(session: &Session, name: &str, cid: &str) -> Result<Value> {
    let request = http::json(
        session.http.put(resource(session, "drive/file")),
        &json!({ "name": name, "cid": cid }),
    )?;
    get_json(request, APP_UNAVAILABLE)
        .await
        .with_context(|| format!("uploaded {cid} but could not file it as `{name}`"))
}

pub(super) async fn delete_drive(session: &Session, name: &str) -> Result<()> {
    let request = http::empty(
        session
            .http
            .delete(resource(session, "drive/file"))
            .query(&[("name", name)]),
    );
    get_json(request, &drive_missing(name)).await?;
    Ok(())
}

pub(super) fn drive_missing(name: &str) -> String {
    format!("Drive file `{name}` was not found. An account the app grants nothing also gets 404.")
}

/// Download with a fresh client so the saved credential is not sent to object storage.
pub(super) async fn download_drive_bytes(url: &str) -> Result<Vec<u8>> {
    let response = crate::http::client()
        .get(url)
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .context("could not download the Drive file")?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        bail!("downloading the Drive file failed with {status}: {body}");
    }
    response
        .bytes()
        .await
        .map_err(reqwest::Error::without_url)
        .context("could not read the Drive file")
        .map(|bytes| bytes.to_vec())
}

/// `GET /data/kv` or `/data/drive` 404s when the app is out of reach, and
/// never because one key or file is missing.
pub(super) async fn ensure_app_visible(session: &Session, collection: &str) -> Result<()> {
    let request = session
        .http
        .get(resource(session, collection))
        .query(&[("limit", "1")]);
    get_json(request, APP_UNAVAILABLE).await?;
    Ok(())
}

/// Confirm this credential may write before any upload is confirmed.
///
/// The filing route checks the sandbox ban before it looks up `cid`, so a
/// cid that cannot exist returns 404 when a write would be accepted and 403
/// when the credential is read-only.
pub(super) async fn ensure_drive_writable(session: &Session, name: &str) -> Result<()> {
    let request = http::json(
        session.http.put(resource(session, "drive/file")),
        &json!({ "name": name, "cid": WRITE_PROBE_CID }),
    )?;
    let (status, body) = send(request).await?;
    if status == StatusCode::NOT_FOUND {
        return Ok(());
    }
    if status.is_success() {
        bail!(
            "the write check filed `{WRITE_PROBE_CID}` as `{name}`; that upload was not supposed to exist"
        );
    }
    Err(explain(status, &body, APP_UNAVAILABLE))
}

/// Every live row whose name is exactly `name`, across pages. The list prefix
/// also matches longer names, and those are not this file.
pub(super) async fn drive_rows_named(session: &Session, name: &str) -> Result<Vec<Value>> {
    let mut cursor = None;
    let mut seen_cursors = std::collections::HashSet::new();
    let mut matched = Vec::new();
    loop {
        let request = session
            .http
            .get(resource(session, "drive"))
            .query(&page_query(Some(name), Some(PAGE_MAX), cursor.as_deref())?);
        let page = get_json(request, APP_UNAVAILABLE).await?;
        let files = array_field(&page, "files", "Drive page")?;
        if files.is_empty() {
            break;
        }
        let mut passed_name = false;
        for file in files {
            if text_field(file, "name")? == name {
                matched.push(without_url(file));
            } else {
                // Names are ordered, so a longer prefix match means this name is done.
                passed_name = true;
                break;
            }
        }
        if passed_name {
            break;
        }
        let Some(next) = page.get("nextCursor").and_then(Value::as_str) else {
            break;
        };
        if next.is_empty() || !seen_cursors.insert(next.to_string()) {
            bail!("Maypop repeated the Drive page cursor");
        }
        cursor = Some(next.to_string());
    }
    Ok(matched)
}

pub(super) fn newest_row(rows: &[Value]) -> Option<&Value> {
    rows.iter()
        .max_by_key(|row| row.get("createdAt").and_then(Value::as_str).unwrap_or(""))
}

pub(super) fn without_url(value: &Value) -> Value {
    let mut copy = value.clone();
    if let Some(object) = copy.as_object_mut() {
        object.remove("url");
    }
    copy
}

async fn get_optional(request: RequestBuilder) -> Result<Option<Value>> {
    let (status, body) = send(request).await?;
    if status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    success_value(status, &body, "").map(Some)
}

pub(super) async fn get_json(request: RequestBuilder, not_found: &str) -> Result<Value> {
    let (status, body) = send(request).await?;
    success_value(status, &body, not_found)
}

async fn send(request: RequestBuilder) -> Result<(StatusCode, String)> {
    let response = request.send().await.context("could not reach Maypop")?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    Ok((status, body))
}

fn success_value(status: StatusCode, body: &str, not_found: &str) -> Result<Value> {
    if status.is_success() {
        if body.trim().is_empty() {
            return Ok(Value::Null);
        }
        return serde_json::from_str(body).context("Maypop returned invalid JSON");
    }
    Err(explain(status, body, not_found))
}

fn explain(status: StatusCode, body: &str, not_found: &str) -> anyhow::Error {
    if status == StatusCode::FORBIDDEN {
        anyhow!(FORBIDDEN)
    } else if status == StatusCode::NOT_FOUND {
        anyhow!("{not_found}")
    } else {
        failure(status, body)
    }
}
