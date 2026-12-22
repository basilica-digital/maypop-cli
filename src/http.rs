//! HTTP request helpers for Maypop API calls.

use anyhow::{Result, anyhow};
use reqwest::{RequestBuilder, StatusCode, Url, header};
use serde::{Deserialize, Serialize};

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

/// Describe a failed Maypop response. A plan refusal says what to buy and where.
/// A storage refusal prints the server's sentence.
pub(crate) fn failure(status: StatusCode, body: &str) -> anyhow::Error {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ApiError {
        code: String,
        error: Option<String>,
        billing_url: Option<String>,
    }
    match serde_json::from_str::<ApiError>(body) {
        Ok(error) if error.code == "plan_required" => {
            let upgrade = error
                .billing_url
                .map(|url| format!(" Upgrade at {url}"))
                .unwrap_or_default();
            anyhow!("The Maypop CLI needs a Pro plan.{upgrade}")
        }
        Ok(error) if error.code == "storage_quota_exceeded" => match error.error {
            Some(text) if !text.is_empty() => anyhow!("{text}"),
            _ => anyhow!("Maypop returned {status}: {body}"),
        },
        _ => anyhow!("Maypop returned {status}: {body}"),
    }
}

#[cfg(test)]
mod tests {
    use reqwest::Client;
    use serde_json::json;

    use super::*;

    #[test]
    fn json_body_has_an_exact_content_length() {
        let request = json(
            Client::new().post("https://example.com"),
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

    #[test]
    fn a_storage_quota_refusal_prints_the_server_sentence() {
        let body = r#"{"error":"This app's storage is full.","code":"storage_quota_exceeded","usedBytes":10,"limitBytes":10}"#;
        let message = failure(StatusCode::PAYMENT_REQUIRED, body).to_string();
        assert_eq!(message, "This app's storage is full.");
        assert!(!message.contains("storage_quota_exceeded"));
        assert!(!message.contains('{'));
    }
}
