//! Browser approval flow used by `maypop auth`.

#[cfg(not(target_os = "windows"))]
use std::process::{Command, Stdio};
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::{
    credentials::{CredentialUser, Credentials},
    http,
    user_commands::successful_json,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartRequest<'a> {
    device_name: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartResponse {
    device_code: String,
    user_code: String,
    verification_uri_complete: String,
    expires_in: u64,
    interval: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TokenRequest<'a> {
    device_code: &'a str,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum TokenResponse {
    Pending {
        interval: u64,
    },
    Expired,
    Complete {
        token: String,
        #[serde(rename = "expiresAt")]
        expires_at: String,
        user: CredentialUser,
    },
}

/// Authenticate in the browser and return a credential ready for persistence.
pub(crate) async fn authenticate(
    client: &Client,
    api_url: &str,
    device_name: &str,
    no_browser: bool,
) -> Result<Credentials> {
    let api_url = api_url.trim_end_matches('/');
    let response = http::json(
        client.post(format!("{api_url}/cli/auth/start")),
        &StartRequest { device_name },
    )?
    .send()
    .await
    .context("could not start Maypop authentication")?;
    let start = successful_json::<StartResponse>(response).await?;
    let verification_url = validate_verification_uri(api_url, &start.verification_uri_complete)?;

    println!("Authorize this device in Maypop:");
    println!("  {verification_url}");
    println!("  Code: {}", start.user_code);
    if !no_browser {
        match open_browser(verification_url.as_str()) {
            Ok(()) => println!("\nOpened your browser. Waiting for approval…"),
            Err(error) => eprintln!("\nCould not open a browser ({error}). Open the URL above."),
        }
    } else {
        println!("\nWaiting for approval…");
    }

    let deadline = Instant::now() + Duration::from_secs(start.expires_in);
    let mut interval = start.interval.max(1);
    loop {
        if Instant::now() >= deadline {
            bail!("authentication expired; run `maypop auth` again");
        }
        tokio::time::sleep(Duration::from_secs(interval)).await;
        let response = http::json(
            client
                .post(format!("{api_url}/cli/auth/token"))
                .timeout(Duration::from_secs(30)),
            &TokenRequest {
                device_code: &start.device_code,
            },
        )?
        .send()
        .await
        .context("lost connection while waiting for Maypop approval")?;
        match successful_json::<TokenResponse>(response).await? {
            TokenResponse::Pending {
                interval: server_interval,
            } => interval = server_interval.max(1),
            TokenResponse::Expired => {
                bail!("authentication expired; run `maypop auth` again")
            }
            TokenResponse::Complete {
                token,
                expires_at,
                user,
            } => {
                return Ok(Credentials {
                    api_url: api_url.into(),
                    token,
                    expires_at,
                    user,
                });
            }
        }
    }
}

enum ProcessVar {
    Shelf,
    User,
    Username,
    Hostname,
    ComputerName,
}

// A new variable must not be routed through here without updating the env-read ratchet.
fn read_env(which: ProcessVar) -> Option<String> {
    let name = match which {
        ProcessVar::Shelf => "MAYPOP_SHELF_ENABLED",
        ProcessVar::User => "USER",
        ProcessVar::Username => "USERNAME",
        ProcessVar::Hostname => "HOSTNAME",
        ProcessVar::ComputerName => "COMPUTERNAME",
    };
    std::env::var(name).ok()
}

pub(crate) fn shelf_folder_flag() -> Option<String> {
    read_env(ProcessVar::Shelf)
}

pub(crate) fn shelf_folder_enabled() -> bool {
    shelf_folder_flag().as_deref() == Some("1")
}

pub(crate) fn default_device_name() -> String {
    let user = read_env(ProcessVar::User).or_else(|| read_env(ProcessVar::Username));
    let host = read_env(ProcessVar::Hostname).or_else(|| read_env(ProcessVar::ComputerName));
    match (user, host) {
        (Some(user), Some(host)) => format!("{user}@{host}"),
        (_, Some(host)) => host,
        _ => "Maypop CLI".into(),
    }
}

const VERIFICATION_PATH: &str = "/cli/auth";

fn is_shell_metachar(ch: char) -> bool {
    matches!(
        ch,
        '&' | '|' | ';' | '`' | '$' | '<' | '>' | '"' | '\'' | '\\' | '^' | '(' | ')' | '{' | '}'
    )
}

fn contains_unsafe_url_char(raw: &str) -> bool {
    raw.chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || is_shell_metachar(ch))
}

fn is_loopback_host(host: Option<Host<&str>>) -> bool {
    match host {
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(addr)) => addr == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(addr)) => addr == Ipv6Addr::LOCALHOST,
        None => false,
    }
}

fn has_raw_userinfo(raw: &str) -> bool {
    let Some((_, after_scheme)) = raw.split_once("://") else {
        return false;
    };
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    after_scheme[..authority_end].contains('@')
}

/// Validate `verification_uri_complete` returned by `/cli/auth/start` against `api_url`.
///
/// Rules:
/// - Reject control characters, whitespace, and shell metacharacters before and after parsing.
/// - Require `https`; permit `http` only when both `api_url` and the verification URL target
///   loopback hosts (`localhost`, `127.0.0.1`, `[::1]`).
/// - Reject userinfo (`user[:pass]@`) and require the exact path `/cli/auth`.
/// - Allow loopback-to-loopback across ports/loopback aliases (for local dev), or require both
///   non-loopback hosts to share the same Mozilla Public Suffix List registrable domain (or the
///   exact same IP address when `api_url` uses a raw non-loopback IP).
fn validate_verification_uri(api_url: &str, verification_uri: &str) -> Result<Url> {
    let api = Url::parse(api_url).context("invalid Maypop API URL")?;
    if api.host().is_none() {
        bail!("Maypop API URL must include a host");
    }

    if verification_uri.is_empty() || contains_unsafe_url_char(verification_uri) {
        bail!(
            "refusing to open verification URL: server returned unsafe or control characters; check your configured API URL"
        );
    }

    let parsed = Url::parse(verification_uri)
        .context("refusing to open verification URL: server returned a malformed URL")?;
    if contains_unsafe_url_char(parsed.as_str()) {
        bail!(
            "refusing to open verification URL: parsed URL contains unsafe characters; check your configured API URL"
        );
    }

    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || has_raw_userinfo(verification_uri)
    {
        bail!("refusing to open verification URL: userinfo is not allowed");
    }

    let api_loopback = is_loopback_host(api.host());
    let ver_loopback = is_loopback_host(parsed.host());

    match parsed.scheme() {
        "https" => {}
        "http" if api_loopback && ver_loopback => {}
        "http" => {
            bail!(
                "refusing to open verification URL: `http` is only allowed when both the API and verification hosts are loopback"
            );
        }
        scheme => {
            bail!("refusing to open verification URL: disallowed scheme `{scheme}`");
        }
    }

    if parsed.path() != VERIFICATION_PATH {
        bail!(
            "refusing to open verification URL: unexpected path `{}` (expected `{VERIFICATION_PATH}`)",
            parsed.path()
        );
    }

    if api_loopback && ver_loopback {
        return Ok(parsed);
    }
    if api_loopback != ver_loopback {
        bail!(
            "refusing to open verification URL: cannot mix loopback and non-loopback hosts for API `{api_url}`"
        );
    }

    match (api.host(), parsed.host()) {
        (Some(Host::Domain(api_domain)), Some(Host::Domain(ver_domain))) => {
            let api_site = psl2::lookup(api_domain).and_then(|domain| domain.registrable_domain());
            let ver_site = psl2::lookup(ver_domain).and_then(|domain| domain.registrable_domain());
            match (api_site, ver_site) {
                (Some(expected), Some(actual)) if expected == actual => Ok(parsed),
                _ => bail!(
                    "refusing to open verification URL: host `{ver_domain}` does not match API site `{api_domain}`"
                ),
            }
        }
        (Some(Host::Ipv4(api_ip)), Some(Host::Ipv4(ver_ip))) if api_ip == ver_ip => Ok(parsed),
        (Some(Host::Ipv6(api_ip)), Some(Host::Ipv6(ver_ip))) if api_ip == ver_ip => Ok(parsed),
        _ => bail!(
            "refusing to open verification URL: host does not match configured API `{api_url}`"
        ),
    }
}

#[cfg(any(target_os = "windows", test))]
fn encode_utf16_nul(value: &str) -> Result<Vec<u16>> {
    if value.contains('\0') {
        bail!("browser URL must not contain embedded NUL characters");
    }
    Ok(value.encode_utf16().chain(std::iter::once(0)).collect())
}

#[cfg(target_os = "windows")]
fn open_browser(url: &str) -> Result<()> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    let operation = encode_utf16_nul("open")?;
    let target = encode_utf16_nul(url)?;
    // SAFETY: `operation` and `target` are valid NUL-terminated UTF-16 buffers that stay alive
    // for the duration of the `ShellExecuteW` call; null pointers are permitted for the optional
    // window handle, parameters, and working directory.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    let status = result.addr();
    if status <= 32 {
        bail!("browser launcher failed (ShellExecuteW error code {status})");
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn open_browser(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");

    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("browser launcher failed")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_response_deserializes_the_wire_format() {
        let response: TokenResponse = serde_json::from_value(serde_json::json!({
            "status": "complete",
            "token": "mpat_secret",
            "expiresAt": "2027-01-01T00:00:00Z",
            "user": {
                "id": "00000000-0000-0000-0000-000000000001",
                "username": "gustavo",
                "name": "Gustavo",
                "email": "gustavo@example.com",
                "gitUserId": "user_gustavo",
                "gitServerUrl": "https://api.app.maypop.ai/git"
            }
        }))
        .unwrap();
        assert!(matches!(response, TokenResponse::Complete { .. }));
    }

    fn serve(
        listener: std::net::TcpListener,
        replies: Vec<(&'static str, &'static str)>,
    ) -> std::thread::JoinHandle<Vec<String>> {
        use std::io::{BufRead, BufReader, Read, Write};
        std::thread::spawn(move || {
            let mut heads = Vec::new();
            for (status, body) in replies {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let mut length = 0;
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                heads.push(head);
                reader.read_exact(&mut vec![0; length]).unwrap();
                write!(
                    reader.get_mut(),
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            heads
        })
    }

    #[tokio::test]
    async fn a_plan_refusal_ends_the_poll_with_the_server_sentence_and_billing_link() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let api_url = format!("http://{}", listener.local_addr().unwrap());
        serve(
            listener,
            vec![
                (
                    "200 OK",
                    r#"{"deviceCode":"mda1.x.y","userCode":"ZELL-JC3J","verificationUri":"http://localhost:1420/cli/auth","verificationUriComplete":"http://localhost:1420/cli/auth?code=ZELLJC3J","expiresIn":600,"interval":1}"#,
                ),
                (
                    "402 Payment Required",
                    r#"{"code":"plan_required","error":"The Maypop CLI is included with Pro.","billingUrl":"https://app.maypop.ai/user/user_1?tab=billing"}"#,
                ),
            ],
        );

        let Err(error) = authenticate(&crate::http::client(), &api_url, "test", true).await else {
            panic!("a plan refusal ends authentication");
        };
        assert_eq!(
            error.to_string(),
            "The Maypop CLI is included with Pro. Upgrade at https://app.maypop.ai/user/user_1?tab=billing"
        );
    }

    #[tokio::test]
    async fn signed_out_and_signed_in_requests_carry_the_cli_version() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let api_url = format!("http://{}", listener.local_addr().unwrap());
        let server = serve(listener, vec![("200 OK", "{}"), ("200 OK", "{}")]);
        let signed_in = crate::user_commands::client(Some("mpat_test")).unwrap();
        for client in [crate::http::client(), signed_in] {
            client.get(&api_url).send().await.unwrap();
        }

        let version = env!("CARGO_PKG_VERSION");
        let heads = server.join().unwrap();
        for head in &heads {
            for expected in [
                format!("x-maypop-client-version: {version}\r\n"),
                format!("user-agent: maypop-cli/{version}\r\n"),
            ] {
                assert!(head.contains(&expected), "{head}");
            }
        }
        assert!(heads[1].contains("authorization: Bearer mpat_test\r\n"));
    }

    #[test]
    fn valid_verification_urls_pass_for_prod_dev_and_loopback() {
        for (api_url, verification_uri) in [
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth?code=abc",
            ),
            (
                "https://api.app.maypop.ai",
                "https://app.maypop.ai/cli/auth?code=ZELLJC3J",
            ),
            (
                "https://api.dev.maypop.ai",
                "https://dev.maypop.ai/cli/auth?code=abc",
            ),
            (
                "http://localhost:3000",
                "http://localhost:1420/cli/auth?code=abc",
            ),
            (
                "http://127.0.0.1:3000",
                "http://localhost:1420/cli/auth?code=abc",
            ),
            (
                "http://[::1]:3000",
                "http://127.0.0.1:1420/cli/auth?code=abc",
            ),
            (
                "http://localhost:3000",
                "https://[::1]:1420/cli/auth?code=abc",
            ),
            (
                "https://api.foo.co.uk",
                "https://foo.co.uk/cli/auth?code=abc",
            ),
            (
                "https://198.51.100.10",
                "https://198.51.100.10/cli/auth?code=abc",
            ),
        ] {
            let validated = validate_verification_uri(api_url, verification_uri)
                .unwrap_or_else(|error| panic!("{api_url} -> {verification_uri}: {error}"));
            assert_eq!(validated.as_str(), verification_uri);
        }
    }

    #[test]
    fn untrusted_schemes_hosts_paths_and_injection_payloads_are_rejected() {
        for (api_url, verification_uri) in [
            // Disallowed schemes
            ("https://api.app.maypop.ai", "file:///etc/passwd"),
            ("https://api.app.maypop.ai", "javascript:alert(1)"),
            ("https://api.app.maypop.ai", "smb://evil.example/share"),
            (
                "https://api.app.maypop.ai",
                "http://maypop.ai/cli/auth?code=abc",
            ),
            (
                "http://api.app.maypop.ai",
                "http://maypop.ai/cli/auth?code=abc",
            ),
            (
                "https://api.app.maypop.ai",
                "http://localhost:1420/cli/auth?code=abc",
            ),
            // Foreign hosts, suffix spoofing, public-suffix isolation, and IP mismatches
            (
                "https://api.app.maypop.ai",
                "https://evil.example/cli/auth?code=abc",
            ),
            (
                "https://api.app.maypop.ai",
                "https://evil-maypop.ai/cli/auth?code=abc",
            ),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai.evil.example/cli/auth?code=abc",
            ),
            (
                "http://localhost:3000",
                "https://maypop.ai/cli/auth?code=abc",
            ),
            (
                "https://api.foo.co.uk",
                "https://bar.co.uk/cli/auth?code=abc",
            ),
            (
                "https://api.foo.run.app",
                "https://bar.run.app/cli/auth?code=abc",
            ),
            ("https://co.uk", "https://co.uk/cli/auth?code=abc"),
            (
                "https://198.51.100.10",
                "https://198.51.100.11/cli/auth?code=abc",
            ),
            (
                "https://api.app.maypop.ai",
                "https://198.51.100.10/cli/auth?code=abc",
            ),
            // Userinfo
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai@evil.example/cli/auth?code=abc",
            ),
            (
                "https://api.app.maypop.ai",
                "https://user:pass@maypop.ai/cli/auth?code=abc",
            ),
            (
                "https://api.app.maypop.ai",
                "https://@maypop.ai/cli/auth?code=abc",
            ),
            // Wrong paths
            ("https://api.app.maypop.ai", "https://maypop.ai/other"),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth/extra?code=abc",
            ),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth/?code=abc",
            ),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/../other?code=abc",
            ),
            // Control characters (checked before `url::Url::parse` strips `\t`, `\r`, `\n`)
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth?code=abc\r\n",
            ),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth?code=ab\tc",
            ),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth?code=abc\0",
            ),
            // Shell metacharacter payloads
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth?code=abc& calc.exe",
            ),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth?code=abc&calc.exe",
            ),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth?code=abc| whoami",
            ),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth?code=abc|whoami",
            ),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth?code=abc;whoami",
            ),
            (
                "https://api.app.maypop.ai",
                "https://maypop.ai/cli/auth?code=$(whoami)",
            ),
        ] {
            assert!(
                validate_verification_uri(api_url, verification_uri).is_err(),
                "expected rejection for {api_url} -> {verification_uri:?}"
            );
        }
    }

    #[test]
    fn utf16_nul_encoding_terminates_and_rejects_embedded_nuls() {
        assert_eq!(encode_utf16_nul("").unwrap(), vec![0]);
        assert_eq!(
            encode_utf16_nul("open").unwrap(),
            vec![b'o' as u16, b'p' as u16, b'e' as u16, b'n' as u16, 0]
        );
        let url = "https://maypop.ai/cli/auth?code=ABC123";
        let encoded = encode_utf16_nul(url).unwrap();
        assert_eq!(encoded.last(), Some(&0));
        assert_eq!(
            String::from_utf16(&encoded[..encoded.len() - 1]).unwrap(),
            url
        );

        assert!(encode_utf16_nul("https://maypop.ai/\0evil").is_err());
        assert!(encode_utf16_nul("\0").is_err());
    }
}
