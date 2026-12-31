//! HTTP request helpers for Maypop API calls.

use anyhow::{Result, anyhow};
use reqwest::{Client, ClientBuilder, Method, RequestBuilder, StatusCode, Url, header};
use serde::{Deserialize, Serialize};

use crate::auth::is_loopback_host;

pub(crate) fn client_builder() -> ClientBuilder {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let mut headers = header::HeaderMap::new();
    headers.insert(
        "x-maypop-client-version",
        header::HeaderValue::from_static(env!("CARGO_PKG_VERSION")),
    );
    Client::builder()
        .user_agent(concat!("maypop-cli/", env!("CARGO_PKG_VERSION")))
        .default_headers(headers)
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

const LOCAL_API_PORT: u16 = 3000;
const LOCAL_WEB_PORT: u16 = 1420;
const LOCAL_STACK_PORT_STEP: usize = 100;
const LAST_LOCAL_STACK_OFFSET: u16 = 900;

fn local_web_origin(api_url: &Url) -> Option<Url> {
    let api_port = api_url.port()?;
    let offset = (0..=LAST_LOCAL_STACK_OFFSET)
        .step_by(LOCAL_STACK_PORT_STEP)
        .find(|offset| LOCAL_API_PORT + offset == api_port)?;
    Url::parse(&format!("http://localhost:{}", LOCAL_WEB_PORT + offset)).ok()
}

pub(crate) fn web_origin(api_url: &Url) -> Option<Url> {
    if is_loopback_host(api_url.host()) {
        return local_web_origin(api_url);
    }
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

/// Make a settings path absolute on the web origin the API host belongs to.
pub(crate) fn settings_url(web: Option<&Url>, url: String) -> String {
    web.filter(|_| url.starts_with('/') && !url.starts_with("//"))
        .and_then(|origin| origin.join(&url).ok())
        .map_or(url, |absolute| absolute.to_string())
}

/// Describe a failed Maypop response. A plan, limit, storage or account refusal
/// prints the server's sentence, and where to upgrade when the server says.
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
    failure_with_target(Some((method, url)), status, body)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiError {
    code: Option<String>,
    error: Option<String>,
    billing_url: Option<String>,
}

fn failure_with_target(
    target: Option<(&Method, &Url)>,
    status: StatusCode,
    body: &str,
) -> anyhow::Error {
    let route = target
        .map(|(method, url)| format!(" for {method} {}", url.path()))
        .unwrap_or_default();
    let Ok(error) = serde_json::from_str::<ApiError>(body) else {
        return match plain_text(body) {
            Some(text) => anyhow!("Maypop returned {status}{route}: {text}"),
            None => anyhow!("Maypop returned {status}{route}"),
        };
    };
    let code = error.code.as_deref().unwrap_or_default();
    if code == "unauthorized" {
        return anyhow!("token expired or revoked");
    }
    let sentence = error
        .error
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let refused_by_plan = code == "plan_required"
        || error.billing_url.is_some()
        || status == StatusCode::PAYMENT_REQUIRED
        || (status == StatusCode::TOO_MANY_REQUESTS && code != "rate_limited");
    if refused_by_plan || SENTENCE_CODES.contains(&code) {
        let sentence = sentence
            .or((code == "plan_required").then_some("Your Maypop plan does not allow this."));
        if let Some(sentence) = sentence {
            let web = target.and_then(|(_, url)| web_origin(url));
            let upgrade = error
                .billing_url
                .map(|url| format!(" Upgrade at {}", settings_url(web.as_ref(), url)))
                .unwrap_or_default();
            return anyhow!("{sentence}{upgrade}");
        }
    }
    let code = match code {
        "" => String::new(),
        code => format!(" ({code})"),
    };
    match sentence {
        Some(sentence) => anyhow!("Maypop returned {status}{route}{code}: {sentence}"),
        None => anyhow!("Maypop returned {status}{route}{code}"),
    }
}

/// The readable part of an error body that is not a Maypop JSON error.
fn plain_text(body: &str) -> Option<String> {
    const MAX_CHARS: usize = 300;
    let text = body.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.chars().next()? {
        '<' => Some("the response was a web page, not a Maypop error".into()),
        '{' | '[' | '"' => None,
        _ => Some(text.chars().take(MAX_CHARS).collect()),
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
    fn failure_for_names_the_route_without_query_credentials_or_page_markup() {
        let url = Url::parse(
            "https://user:secret-pass@api.example.invalid/bundles/presign?token=top-secret&stage=true#frag",
        )
        .unwrap();
        let html = "<!doctype html><title>403</title>403 Forbidden";
        let message = failure_for(&Method::POST, &url, StatusCode::FORBIDDEN, html).to_string();
        assert_eq!(
            message,
            "Maypop returned 403 Forbidden for POST /bundles/presign: the response was a web page, not a Maypop error"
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

    #[test]
    fn an_app_limit_refusal_links_to_billing_on_the_web_app_the_cli_targets() {
        let body = r#"{"code":"active_app_limit_reached","error":"Your plan includes 15 active apps.","billingUrl":"/settings?tab=billing"}"#;
        for (api, web) in [
            ("https://api.app.maypop.ai", "https://app.maypop.ai"),
            ("https://api.dev.maypop.ai", "https://dev.maypop.ai"),
            ("http://localhost:3000", "http://localhost:1420"),
            ("http://127.0.0.1:3200", "http://localhost:1620"),
        ] {
            let url = Url::parse(&format!("{api}/cli/apps")).unwrap();
            assert_eq!(
                failure_for(&Method::POST, &url, StatusCode::PAYMENT_REQUIRED, body).to_string(),
                format!("Your plan includes 15 active apps. Upgrade at {web}/settings?tab=billing")
            );
        }
    }

    #[test]
    fn a_loopback_api_on_an_unknown_port_has_no_guessed_web_origin() {
        for api in [
            "http://localhost",
            "http://localhost:3050",
            "http://127.0.0.1:4000",
        ] {
            assert_eq!(web_origin(&Url::parse(api).unwrap()), None, "{api}");
        }
    }

    #[test]
    fn refusals_read_as_text_and_never_as_json() {
        let url = Url::parse("https://api.dev.maypop.ai/cli/apps").unwrap();
        for (status, body, expected) in [
            (
                402,
                r#"{"code":"plan_required","error":"Hiding the badge needs Explorer.","billingUrl":"/settings?tab=billing"}"#,
                "Hiding the badge needs Explorer. Upgrade at https://dev.maypop.ai/settings?tab=billing",
            ),
            (
                429,
                r#"{"code":"a_future_limit","error":"You reached today's publish limit."}"#,
                "You reached today's publish limit.",
            ),
            (
                402,
                r#"{"code":"plan_required","billingUrl":"https://maypop.ai/billing"}"#,
                "Your Maypop plan does not allow this. Upgrade at https://maypop.ai/billing",
            ),
            (
                409,
                r#"{"code":"a_future_code","error":"This name is taken."}"#,
                "Maypop returned 409 Conflict for POST /cli/apps (a_future_code): This name is taken.",
            ),
            (
                500,
                r#"{"code":"internal"}"#,
                "Maypop returned 500 Internal Server Error for POST /cli/apps (internal)",
            ),
            (
                400,
                r#"{"detail":{"field":"name"}}"#,
                "Maypop returned 400 Bad Request for POST /cli/apps",
            ),
            (
                400,
                r#"{"code":7,"error":["name"]}"#,
                "Maypop returned 400 Bad Request for POST /cli/apps",
            ),
            (
                502,
                " \n",
                "Maypop returned 502 Bad Gateway for POST /cli/apps",
            ),
            (
                503,
                "upstream connect error\n",
                "Maypop returned 503 Service Unavailable for POST /cli/apps: upstream connect error",
            ),
        ] {
            let status = StatusCode::from_u16(status).unwrap();
            assert_eq!(
                failure_for(&Method::POST, &url, status, body).to_string(),
                expected
            );
        }
    }
}
