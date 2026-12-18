//! App selection and authentication for app-scoped commands.

use anyhow::{Context, Result, bail};
use reqwest::Client;
use uuid::Uuid;

use crate::{
    credentials::{self, TokenOverride, api_urls_match},
    user_commands::{client, connected_checkout, required_token},
};

/// An authenticated connection to one Maypop app.
pub(crate) struct Session {
    pub(crate) app_id: Uuid,
    pub(crate) api_url: String,
    pub(crate) http: Client,
}

/// Resolve the app and the saved credential. `--app` wins over the checkout.
pub(crate) fn open_session(
    profile: Option<&str>,
    explicit_url: Option<&str>,
    explicit_token: Option<TokenOverride<'_>>,
    app: Option<uuid::Uuid>,
) -> Result<Session> {
    let (app_id, api_url) = match connected_checkout()? {
        Some((app_id, api_url)) => {
            if let Some(explicit_url) = explicit_url {
                if !api_urls_match(&api_url, explicit_url) {
                    bail!("--url does not match this repository's Maypop server ({api_url})");
                }
            }
            (app.unwrap_or(app_id), api_url)
        }
        None => {
            let Some(app) = app else {
                bail!(
                    "pass --app, or run this inside an app repository created with `maypop init`"
                );
            };
            let api_url = match explicit_url {
                Some(url) => credentials::api_origin(url)?,
                None => {
                    let profile = profile
                        .context("could not resolve a Maypop profile; pass --profile or --url")?;
                    credentials::api_url_for(profile, None)?
                }
            };
            (app, api_url)
        }
    };
    let token = required_token(&api_url, profile, explicit_token)?;
    Ok(Session {
        app_id,
        api_url,
        http: client(Some(&token))?,
    })
}
