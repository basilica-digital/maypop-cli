//! HTTP request helpers for Maypop API calls.

use anyhow::{Result, anyhow};
use reqwest::{Client, ClientBuilder, Method, RequestBuilder, StatusCode, Url, header};
use serde::{Deserialize, Serialize};

pub(crate) fn client_builder() -> ClientBuilder {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    Client::builder()
}

pub(crate) fn client() -> Client {
    client_builder().build().expect("build the HTTP client")
}

pub(crate) fn json<T: Serialize>(request: RequestBuilder, value: &T) -> Result<RequestBuilder> {
    let body = serde_json::to_vec(value)?;
    Ok(request
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, body.len())
        .body(body))
}

pub(crate) fn empty(request: RequestBuilder) -> RequestBuilder {
    request.header(header::CONTENT_LENGTH, 0)
}

/// Find the web origin for an API host that uses the `api.` label.
pub(crate) fn web_origin(api_url: &Url) -> Option<Url> {
    let host = api_url.host_str()?.strip_prefix("api.")?;
    let mut web = Url::parse(&api_url.origin().ascii_serialization()).ok()?;
    web.set_host(Some(host)).ok()?;
    Some(web)
}

const SENTENCE_CODES: [&str; 7] = [
    "storage_quota_exceeded",
    "terms_required",
    "age_required",
    "under_minimum_age",
    "account_suspended",
    "account_scheduled_for_deletion",
    "account_not_created",
];

/// Describe a failed Maypop response. A plan refusal says what to buy and where.
/// A storage or account refusal prints the server's sentence.
pub(crate) fn failure(status: StatusCode, body: &str) -> anyhow::Error {
    failure_with_target(None, status, body)
}

/// Describe a failed Maypop response with its HTTP method and route path (never
/// query strings, fragments, host, or userinfo).
pub(crate) fn failure_for(
    method: &Method,
    url: &Url,
    status: StatusCode,
    body: &str,
) -> anyhow::Error {
    failure_with_target(Some((method.as_str(), url.path())), status, body)
}

fn failure_with_target(
    target: Option<(&str, &str)>,
    status: StatusCode,
    body: &str,
) -> anyhow::Error {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ApiError {
        code: String,
        error: Option<String>,
        billing_url: Option<String>,
    }
    let fallback = || match target {
        Some((method, path)) => anyhow!("Maypop returned {status} for {method} {path}: {body}"),
        None => anyhow!("Maypop returned {status}: {body}"),
    };
    match serde_json::from_str::<ApiError>(body) {
        Ok(error) if error.code == "plan_required" => {
            let upgrade = error
                .billing_url
                .map(|url| format!(" Upgrade at {url}"))
                .unwrap_or_default();
            anyhow!("The Maypop CLI needs a Pro plan.{upgrade}")
        }
        Ok(error) if error.code == "unauthorized" => anyhow!("token expired or revoked"),
        Ok(error) if SENTENCE_CODES.contains(&error.code.as_str()) => match error.error {
            Some(text) if !text.is_empty() => anyhow!("{text}"),
            _ => fallback(),
        },
        _ => fallback(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn json_body_has_an_exact_content_length() {
        let request = json(
            client().post("https://example.com"),
            &json!({ "name": "Brew" }),
        )
        .unwrap()
        .build()
        .unwrap();
        let body = request.body().and_then(reqwest::Body::as_bytes).unwrap();

        assert_eq!(
            request.headers()[header::CONTENT_LENGTH],
            body.len().to_string()
        );
        assert_eq!(request.headers()[header::CONTENT_TYPE], "application/json");
    }

    // INTENT(a_storage_quota_refusal_prints_the_server_sentence): The printed sentence now includes
    // the Usage settings URL.
    #[test]
    fn a_storage_quota_refusal_prints_the_server_sentence() {
        let body = r#"{"error":"Your storage is full (1.0 GB of 1.0 GB). Delete files or upgrade at maypop.ai/settings?tab=usage.","code":"storage_quota_exceeded","usedBytes":10,"limitBytes":10}"#;
        let message = failure(StatusCode::PAYMENT_REQUIRED, body).to_string();
        assert_eq!(
            message,
            "Your storage is full (1.0 GB of 1.0 GB). Delete files or upgrade at maypop.ai/settings?tab=usage."
        );
        assert!(!message.contains("storage_quota_exceeded"));
        assert!(!message.contains('{'));
    }

    #[test]
    fn failure_for_includes_method_and_route_path_without_query_or_credentials() {
        let url = Url::parse(
            "https://user:secret-pass@api.example.invalid/bundles/presign?token=top-secret&stage=true#frag",
        )
        .unwrap();
        let html = "<!doctype html><title>403</title>403 Forbidden";
        let message = failure_for(&Method::POST, &url, StatusCode::FORBIDDEN, html).to_string();
        assert_eq!(
            message,
            format!("Maypop returned 403 Forbidden for POST /bundles/presign: {html}")
        );
        for leaked in [
            "top-secret",
            "secret-pass",
            "stage=true",
            "frag",
            "api.example.invalid",
        ] {
            assert!(!message.contains(leaked), "leaked {leaked} in {message}");
        }

        let quota = r#"{"error":"Your storage is full.","code":"storage_quota_exceeded"}"#;
        assert_eq!(
            failure_for(&Method::POST, &url, StatusCode::PAYMENT_REQUIRED, quota).to_string(),
            "Your storage is full."
        );
    }
}
