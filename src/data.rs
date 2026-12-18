//! Owner and app-admin access to one app's KV entries and Drive files.
//!
//! Writes and deletes print the change and do nothing until `--yes`. Each
//! one names a single key or file.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde_json::{Value, json};

use crate::{
    app_session::Session,
    bundle_upload::upload_confirmed_file,
    http::{self, failure},
};

const PAGE_MAX: u32 = 100;
const KEY_MAX: usize = 1024;
const NAME_MAX: usize = 512;
const FORBIDDEN: &str = "Only the app's owner or an app admin can inspect or change this app's data, and credentials held by a Studio sandbox are read-only.";
const APP_UNAVAILABLE: &str = "This app was not found, or this account has no access to it.";
/// Not a uuid, so it cannot be a real upload cid. A filing PUT of this cid
/// reaches the write check and then 404s on the lookup when the credential
/// may write.
const WRITE_PROBE_CID: &str = "maypop-cli-write-probe";

#[derive(Debug)]
pub(crate) enum KvSetOutcome {
    DryRun {
        new_entry: bool,
        old_value: Option<Value>,
        new_value: Value,
    },
    Applied(Value),
}

#[derive(Debug)]
pub(crate) enum KvRemoveOutcome {
    DryRun(Value),
    Applied,
}

#[derive(Debug)]
pub(crate) enum DrivePutOutcome {
    DryRun {
        name: String,
        bytes: u64,
        /// Live rows that already use this exact name. Putting adds another.
        existing_count: usize,
        newest: Option<Value>,
    },
    Applied(Value),
}

#[derive(Debug)]
pub(crate) enum DriveRemoveOutcome {
    DryRun(Vec<Value>),
    Applied { count: usize },
}

pub(crate) async fn kv_ls(
    session: &Session,
    json_output: bool,
    prefix: Option<&str>,
    limit: Option<u32>,
    cursor: Option<&str>,
) -> Result<Value> {
    let mut request = session.http.get(resource(session, "kv"));
    let query = page_query(prefix, limit, cursor)?;
    if !query.is_empty() {
        request = request.query(&query);
    }
    let page = get_json(request, APP_UNAVAILABLE).await?;
    print_kv_page(&page, json_output)?;
    Ok(page)
}

pub(crate) async fn kv_get(session: &Session, json_output: bool, key: &str) -> Result<()> {
    let entry = require_kv(session, key).await?;
    if json_output {
        print_json(&entry)?;
    } else {
        let value = entry.get("value").unwrap_or(&Value::Null);
        println!("{}", serde_json::to_string_pretty(value)?);
    }
    Ok(())
}

pub(crate) async fn kv_set(
    session: &Session,
    json_output: bool,
    key: &str,
    raw_value: &str,
    yes: bool,
) -> Result<KvSetOutcome> {
    require_key(key)?;
    let new_value = parse_kv_value(raw_value)?;
    // A missing key and an app this account cannot see are both 404 on the
    // entry route. The list 404s only for the app, so check that first.
    ensure_app_visible(session, "kv").await?;
    let outcome = if yes {
        let applied = mutate_kv(session, key, Some(&new_value)).await?;
        KvSetOutcome::Applied(applied)
    } else {
        let current = read_kv(session, key).await?;
        KvSetOutcome::DryRun {
            new_entry: current.is_none(),
            old_value: current
                .as_ref()
                .and_then(|entry| entry.get("value").cloned()),
            new_value,
        }
    };
    print_kv_set(key, &outcome, json_output)?;
    Ok(outcome)
}

pub(crate) async fn kv_rm(
    session: &Session,
    json_output: bool,
    key: &str,
    yes: bool,
) -> Result<KvRemoveOutcome> {
    require_key(key)?;
    ensure_app_visible(session, "kv").await?;
    let entry = require_kv(session, key).await?;
    let outcome = if yes {
        mutate_kv(session, key, None).await?;
        KvRemoveOutcome::Applied
    } else {
        KvRemoveOutcome::DryRun(entry)
    };
    print_kv_rm(key, &outcome, json_output)?;
    Ok(outcome)
}

pub(crate) async fn drive_ls(
    session: &Session,
    json_output: bool,
    prefix: Option<&str>,
    limit: Option<u32>,
    cursor: Option<&str>,
) -> Result<Value> {
    let mut request = session.http.get(resource(session, "drive"));
    let query = page_query(prefix, limit, cursor)?;
    if !query.is_empty() {
        request = request.query(&query);
    }
    let page = get_json(request, APP_UNAVAILABLE).await?;
    print_drive_page(&page, json_output)?;
    Ok(page)
}

pub(crate) async fn drive_get(
    session: &Session,
    json_output: bool,
    name: &str,
    output: Option<&Path>,
) -> Result<()> {
    let file = require_drive(session, name).await?;
    if json_output && output.is_none() {
        return print_json(&file);
    }
    let url = file
        .get("url")
        .and_then(Value::as_str)
        .context("Maypop did not return a download URL")?;
    let bytes = download_drive_bytes(url).await?;
    if let Some(path) = output {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("could not create {}", parent.display()))?;
            }
        }
        std::fs::write(path, &bytes)
            .with_context(|| format!("could not write {}", path.display()))?;
        if json_output {
            print_json(&file)?;
        } else {
            println!("Wrote {} bytes to {}", bytes.len(), path.display());
        }
    } else {
        std::io::Write::write_all(&mut std::io::stdout().lock(), &bytes)?;
    }
    Ok(())
}

pub(crate) async fn drive_put(
    session: &Session,
    json_output: bool,
    file: &Path,
    name: Option<&str>,
    yes: bool,
) -> Result<DrivePutOutcome> {
    let metadata =
        std::fs::metadata(file).with_context(|| format!("could not read {}", file.display()))?;
    if !metadata.is_file() {
        bail!("{} is not a file", file.display());
    }
    let name = drive_name(file, name)?;
    let outcome = if yes {
        // List 404 means the app is out of reach. The probe PUT 403s for a
        // read-only credential before any byte is uploaded. Policy, quota,
        // and conflict can still reject the real filing after confirm.
        ensure_app_visible(session, "drive").await?;
        ensure_drive_writable(session, &name).await?;
        let cid =
            upload_confirmed_file(&session.http, &session.api_url, file, "Drive file").await?;
        let applied = put_drive(session, &name, &cid).await?;
        DrivePutOutcome::Applied(applied)
    } else {
        let existing = drive_rows_named(session, &name).await?;
        let existing_count = existing.len();
        DrivePutOutcome::DryRun {
            name: name.clone(),
            bytes: metadata.len(),
            existing_count,
            newest: newest_row(&existing).cloned(),
        }
    };
    print_drive_put(file, &outcome, json_output)?;
    Ok(outcome)
}

pub(crate) async fn drive_rm(
    session: &Session,
    json_output: bool,
    name: &str,
    yes: bool,
) -> Result<DriveRemoveOutcome> {
    require_drive_name(name)?;
    let files = drive_rows_named(session, name).await?;
    if files.is_empty() {
        bail!("{}", drive_missing(name));
    }
    let count = files.len();
    let outcome = if yes {
        delete_drive(session, name).await?;
        DriveRemoveOutcome::Applied { count }
    } else {
        DriveRemoveOutcome::DryRun(files)
    };
    print_drive_rm(name, &outcome, json_output)?;
    Ok(outcome)
}

fn require_key(key: &str) -> Result<()> {
    if key.is_empty() {
        bail!("key is empty");
    }
    if key.len() > KEY_MAX {
        bail!("key is too long");
    }
    Ok(())
}

/// Same name rules as the owner Drive route.
fn require_drive_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= NAME_MAX
        && !name.chars().any(char::is_control)
        && !name.contains('\\')
        && name
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    if ok {
        Ok(())
    } else {
        bail!("invalid Drive file name {name:?}")
    }
}

fn drive_name(file: &Path, name: Option<&str>) -> Result<String> {
    let name = match name {
        Some(name) => name.to_string(),
        None => file
            .file_name()
            .and_then(|name| name.to_str())
            .context("the file name is not UTF-8; pass a Drive name")?
            .to_string(),
    };
    require_drive_name(&name)?;
    Ok(name)
}

fn parse_kv_value(raw: &str) -> Result<Value> {
    let text = if let Some(path) = raw.strip_prefix('@') {
        if path.is_empty() {
            bail!("write the JSON value, or @file to read it from a file");
        }
        std::fs::read_to_string(path).with_context(|| format!("could not read {path}"))?
    } else {
        raw.to_string()
    };
    serde_json::from_str(text.trim()).context("the value must be JSON, or @file containing JSON")
}

fn page_query(
    prefix: Option<&str>,
    limit: Option<u32>,
    cursor: Option<&str>,
) -> Result<Vec<(&'static str, String)>> {
    if let Some(limit) = limit {
        if !(1..=PAGE_MAX).contains(&limit) {
            bail!("--limit must be from 1 to 100");
        }
    }
    let mut pairs = Vec::new();
    if let Some(prefix) = present(prefix) {
        pairs.push(("prefix", prefix.to_string()));
    }
    if let Some(limit) = limit {
        pairs.push(("limit", limit.to_string()));
    }
    if let Some(cursor) = present(cursor) {
        pairs.push(("cursor", cursor.to_string()));
    }
    Ok(pairs)
}

fn present(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

mod output;
mod transport;

use output::*;
use transport::*;

#[cfg(test)]
mod tests;
