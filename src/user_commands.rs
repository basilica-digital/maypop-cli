//! User-facing app workflows built around a normal local Git repository.

use std::{
    collections::HashMap,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Output},
};

use anyhow::{Context, Result, bail};
use reqwest::{Client, Url, header};
use serde::Deserialize;
use serde_json::json;

use crate::{
    bundle_upload,
    credentials::{self, CredentialUser, TokenOverride, api_origin, api_urls_match},
    http as http_request, project,
};

#[cfg(test)]
thread_local! {
    static LAST_GIT_ARGS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEST_GIT_CONFIG_GLOBAL: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

const APP_ID_KEY: &str = "maypop.app-id";
const API_URL_KEY: &str = "maypop.api-url";
/// The remote `maypop init` adds. `publish` finds the app's remote by URL, so
/// `origin` stays free for wherever else the repository lives.
const MAYPOP_REMOTE: &str = "maypop";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateAppResponse {
    app_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublishedVersion {
    app_id: String,
    n: i32,
    source_commit_sha: Option<String>,
    #[serde(default)]
    product_proposals_created: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    id: String,
    name: String,
    description: Option<String>,
    visibility: String,
    link_access: String,
    allow_remixing: bool,
    #[serde(default, deserialize_with = "deserialize_present_rating")]
    content_rating: Option<String>,
    tags: Vec<String>,
    thumbnail_cid: Option<String>,
    #[serde(default)]
    thumbnail_shelf: Option<String>,
    latest_version: i32,
    stable_version: i32,
}

pub(crate) fn shelf_thumbnail_warning(notice: Option<&str>) -> Option<&'static str> {
    if notice == Some("not_found") {
        Some("shelf thumbnail was not found; other app fields were saved")
    } else {
        None
    }
}

fn deserialize_present_rating<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

pub(crate) struct AppConnection {
    repository: PathBuf,
    pub(crate) app_id: uuid::Uuid,
    pub(crate) api_url: String,
    pub(crate) http: Client,
}

/// Build an HTTP client with an optional Maypop bearer credential.
pub(crate) fn client(token: Option<&str>) -> Result<Client> {
    let mut headers = header::HeaderMap::new();
    if let Some(token) = token {
        headers.insert(
            header::AUTHORIZATION,
            header::HeaderValue::from_str(&format!("Bearer {token}"))?,
        );
    }
    Ok(crate::http::client_builder()
        .default_headers(headers)
        .build()?)
}

/// Return an explicit or saved credential, with an actionable error when absent.
pub(crate) fn required_token(
    api_url: &str,
    profile: Option<&str>,
    explicit: Option<TokenOverride<'_>>,
) -> Result<String> {
    if let Some(token) = explicit {
        return Ok(token.for_api(api_url)?.to_string());
    }
    credentials::token_for(api_url, profile)?.with_context(|| match profile {
        Some(profile) => {
            format!("profile `{profile}` is not authenticated; run `maypop --profile {profile} --url {api_url} auth`")
        }
        None => format!("not authenticated for {api_url}; run `maypop --url {api_url} auth`"),
    })
}

async fn current_user(client: &Client, api_url: &str) -> Result<CredentialUser> {
    let response = client
        .get(format!("{}/cli/me", trim_url(api_url)))
        .send()
        .await
        .context("could not reach Maypop")?;
    successful_json_for(reqwest::Method::GET, response).await
}

/// App id and API URL from the checkout `maypop init` configured, when this
/// directory is one. A normal Git repository that is not a Maypop app yields
/// `None` so a command can still take `--app`.
pub(crate) fn connected_checkout() -> Result<Option<(uuid::Uuid, String)>> {
    let cwd = std::env::current_dir().context("could not read the working directory")?;
    let output = git_output(&cwd, &["rev-parse", "--show-toplevel"])?;
    if !output.status.success() {
        return Ok(None);
    }
    let root = String::from_utf8(output.stdout)?.trim().to_string();
    let repository =
        std::fs::canonicalize(root).context("could not resolve the Git repository root")?;
    let Some(app_id) = git_config(&repository, APP_ID_KEY)? else {
        return Ok(None);
    };
    let api_url = required_git_config(&repository, API_URL_KEY)?;
    Ok(Some((parse_app_id(&app_id)?, api_url)))
}

pub(crate) fn app_connection(
    profile: Option<&str>,
    explicit_token: Option<TokenOverride<'_>>,
) -> Result<AppConnection> {
    let repository = repository_root(std::env::current_dir()?)?;
    let app_id = required_app_id(&repository)?;
    let api_url = required_git_config(&repository, API_URL_KEY)?;
    let token = required_token(&api_url, profile, explicit_token)?;
    let http = client(Some(&token))?;
    Ok(AppConnection {
        repository,
        app_id,
        api_url,
        http,
    })
}

pub(crate) async fn successful_json<T: for<'de> Deserialize<'de>>(
    response: reqwest::Response,
) -> Result<T> {
    let status = response.status();
    if status.is_success() {
        return response
            .json()
            .await
            .context("Maypop returned invalid JSON");
    }
    let body = response.text().await.unwrap_or_default();
    Err(http_request::failure(status, &body))
}

pub(crate) async fn successful_json_for<T: for<'de> Deserialize<'de>>(
    method: reqwest::Method,
    response: reqwest::Response,
) -> Result<T> {
    let status = response.status();
    if status.is_success() {
        return response
            .json()
            .await
            .context("Maypop returned invalid JSON");
    }
    let url = response.url().clone();
    let body = response.text().await.unwrap_or_default();
    Err(http_request::failure_for(&method, &url, status, &body))
}

fn parse_app_id(value: &str) -> Result<uuid::Uuid> {
    value
        .parse()
        .with_context(|| format!("invalid Git config `{APP_ID_KEY}`: expected a UUID"))
}

fn required_app_id(repository: &Path) -> Result<uuid::Uuid> {
    let value = required_git_config(repository, APP_ID_KEY)?;
    parse_app_id(&value)
}

fn required_git_config(repository: &Path, key: &str) -> Result<String> {
    git_config(repository, key)?.with_context(|| {
        format!("this repository is missing Git config `{key}`; run `maypop init`")
    })
}

fn trim_url(url: &str) -> &str {
    url.trim_end_matches('/')
}

mod apps;
mod credential_helper;
mod git;
mod git_isolated;

#[cfg(test)]
use apps::*;
pub(crate) use apps::{apply, info, init, migrate, publish, status};
pub(crate) use credential_helper::git_credential;
#[cfg(test)]
use credential_helper::*;
use git::*;

#[cfg(test)]
mod tests;
