//! Product commands exercised through the CLI and an HTTP fixture.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Command, Output},
    time::Duration,
};

use serde_json::{Value, json};

use super::common;

const APP: &str = "11111111-1111-4111-8111-111111111111";
const PRODUCT: &str = "22222222-2222-4222-8222-222222222222";
const OFFER: &str = "33333333-3333-4333-8333-333333333333";
const ARCHIVE: &str = "44444444-4444-4444-8444-444444444444";
const TOKEN: &str = "test-product-token";

#[test]
fn general_help_lists_products() {
    let output = cli().arg("--help").output().unwrap();
    assert!(
        stdout(&output)
            .lines()
            .any(|line| line.trim_start().starts_with("products "))
    );
}

fn product(sale: &str) -> Value {
    json!({
        "id": PRODUCT, "appId": APP, "sku": "plus", "name": "Plus",
        "kind": "monthly", "sale": sale,
        "price": { "id": "55555555-5555-4555-8555-555555555555", "amount": 1299, "currency": "usd" },
        "tier": { "group": "plans", "rank": 2 },
    })
}

fn proposals() -> Value {
    let proposal = |id, action, sku, name, amount| {
        json!({
            "id": id, "sourceVersion": 9, "sourceCommitSha": "abcdef123456",
            "action": { "kind": action, "product": {
                "sku": sku, "name": name, "kind": "one_time", "price": { "amount": amount, "currency": "usd" }
            } },
        })
    };
    json!([
        proposal(OFFER, "offer", "pack", "Starter pack", 399),
        proposal(ARCHIVE, "archive", "old-pack", "Old pack", 299)
    ])
}

struct Exchange<'a> {
    request: &'a str,
    body: Option<Value>,
    status: &'a str,
    response: Value,
}

impl<'a> Exchange<'a> {
    fn ok(request: &'a str, response: Value) -> Self {
        Self {
            request,
            body: None,
            status: "200 OK",
            response,
        }
    }

    fn with_body(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
}

fn cli() -> Command {
    let mut command = Command::new(common::maypop_bin());
    command
        .current_dir(std::env::temp_dir())
        .env_remove("MAYPOP_PROFILE")
        .env(
            "MAYPOP_CONFIG_DIR",
            std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()),
        );
    command
}

fn run(args: &[&str], exchanges: &[Exchange<'_>]) -> Output {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::scope(|scope| {
        let server = scope.spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            for exchange in exchanges {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("{}: {error}", exchange.request),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let (method, suffix) = exchange.request.split_once(' ').unwrap();
                assert_eq!(line.trim_end(), format!("{method} /apps/{APP}/products{suffix} HTTP/1.1"));
                let mut length = 0;
                let mut authenticated = false;
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    let (name, value) = line.split_once(':').unwrap();
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap();
                    }
                    if name.eq_ignore_ascii_case("authorization") {
                        authenticated = value.trim() == format!("Bearer {TOKEN}");
                    }
                }
                assert!(authenticated);
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                match &exchange.body {
                    Some(expected) => assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), *expected),
                    None => assert!(body.is_empty()),
                }
                let response = if exchange.status.starts_with("204") {
                    String::new()
                } else {
                    exchange.response.to_string()
                };
                write!(stream, "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", exchange.status, response.len()).unwrap();
            }
        });
        let output = cli()
            .args(["--url", &url, "--token", TOKEN, "products", "--app", APP])
            .args(args)
            .output()
            .unwrap();
        server.join().unwrap();
        output
    })
}

fn stdout(output: &Output) -> &str {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::str::from_utf8(&output.stdout).unwrap()
}

fn stdout_json(output: &Output) -> Value {
    serde_json::from_str(stdout(output)).unwrap()
}

#[test]
fn list_reports_catalog_and_proposals_with_actionable_ids_and_exact_prices() {
    let mut archived = product("archived");
    archived["extraField"] = json!("preserved");
    let mut live = product("on_sale");
    live["id"] = json!("66666666-6666-4666-8666-666666666666");
    live["sku"] = json!("basic");
    live["name"] = json!("Basic");
    let catalog = json!([archived, live]);
    let pending = proposals();
    let exchanges = [
        Exchange::ok("GET ", catalog.clone()),
        Exchange::ok("GET /proposals", pending.clone()),
    ];
    let output = run(&["list"], &exchanges);
    let human = stdout(&output);
    for field in [
        PRODUCT,
        OFFER,
        ARCHIVE,
        "USD 12.99 monthly",
        "Archived",
        "Basic",
        "On sale",
        "tier plans (rank 2)",
        "Offer · \"Starter pack\"",
        "Archive · \"Old pack\"",
        "Version 9 · commit abcdef123456",
    ] {
        assert!(human.contains(field), "{field} missing from {human}");
    }
    assert_eq!(
        stdout_json(&run(&["list", "--json"], &exchanges)),
        json!({ "products": catalog, "proposals": pending })
    );
}

#[test]
fn proposals_works_without_fetching_the_catalog_and_reports_empty_state() {
    let exchanges = [Exchange::ok("GET /proposals", json!([]))];
    assert!(stdout(&run(&["proposals"], &exchanges)).contains("No pending proposals."));
    assert_eq!(
        stdout_json(&run(&["--json", "proposals"], &exchanges)),
        json!([])
    );
}

#[test]
fn approval_keeps_declared_fields_by_default_and_sends_explicit_overrides() {
    let route = format!("POST /proposals/{OFFER}/approve");
    let approval = || Exchange::ok(&route, product("on_sale"));
    let result = run(
        &["approve", OFFER, "--json"],
        &[approval().with_body(json!({}))],
    );
    assert_eq!(stdout_json(&result), product("on_sale"));
    let result = run(
        &[
            "approve",
            OFFER,
            "--name",
            "New name",
            "--price",
            "1599",
            "--clear-tier",
        ],
        &[approval().with_body(json!({
            "name": "New name", "price": { "amount": 1599, "currency": "usd" }, "tier": null
        }))],
    );
    assert!(stdout(&result).contains("On sale"));
}

#[test]
fn reject_accepts_a_no_content_response() {
    let route = format!("POST /proposals/{OFFER}/reject");
    let result = run(
        &["reject", OFFER, "--json"],
        &[Exchange {
            request: &route,
            body: None,
            status: "204 No Content",
            response: Value::Null,
        }],
    );
    assert_eq!(
        stdout_json(&result),
        json!({ "id": OFFER, "status": "rejected" })
    );
}

#[test]
fn direct_management_targets_the_product_id_and_sends_only_requested_edits() {
    let result = run(
        &[
            "create", "plus", "--name", "Plus", "--kind", "monthly", "--price", "1299", "--group",
            "plans", "--rank", "2", "--json",
        ],
        &[Exchange::ok("POST ", product("on_sale")).with_body(json!({
            "sku": "plus", "name": "Plus", "kind": "monthly",
            "price": { "amount": 1299, "currency": "usd" }, "tier": { "group": "plans", "rank": 2 },
        }))],
    );
    assert_eq!(stdout_json(&result), product("on_sale"));
    let result = run(
        &["update", PRODUCT, "--name", "New name", "--json"],
        &[
            Exchange::ok(&format!("PATCH /{PRODUCT}"), product("on_sale"))
                .with_body(json!({ "name": "New name" })),
        ],
    );
    assert_eq!(stdout_json(&result), product("on_sale"));
    for (command, sale) in [("archive", "archived"), ("restore", "on_sale")] {
        let result = run(
            &[command, PRODUCT, "--json"],
            &[Exchange::ok(
                &format!("POST /{PRODUCT}/{command}"),
                product(sale),
            )],
        );
        assert_eq!(stdout_json(&result)["sale"], sale);
    }
}

#[test]
fn invalid_targets_and_incomplete_or_conflicting_tiers_fail_before_authentication() {
    for (args, error) in [
        (&["approve", "not-a-uuid"][..], "invalid value"),
        (&["update", PRODUCT, "--group", "plans"][..], "--rank"),
        (
            &[
                "approve",
                OFFER,
                "--group",
                "plans",
                "--rank",
                "2",
                "--clear-tier",
            ][..],
            "cannot be used with",
        ),
        (
            &[
                "create", "pack", "--name", "Pack", "--kind", "trial", "--price", "499",
            ][..],
            "invalid value",
        ),
    ] {
        let output = cli().arg("products").args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains(error));
    }
    let result = run(&["update", PRODUCT], &[]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Specify --name"));
}

#[test]
fn refusal_exits_unsuccessfully_and_explains_what_blocked_the_action() {
    let route = format!("POST /proposals/{OFFER}/approve");
    for (status, response, expected) in [
        (
            "402 Payment Required",
            json!({
                "code": "plan_required",
                "error": "Upgrade to Pro to sell from your apps.",
                "billingUrl": "/settings?tab=billing"
            }),
            "Upgrade to Pro",
        ),
        (
            "402 Payment Required",
            json!({ "code": "plan_required", "billingUrl": "/settings?tab=billing" }),
            "Pro plan",
        ),
        (
            "409 Conflict",
            json!({ "code": "payout_account_required", "payoutsUrl": "/settings?tab=payouts" }),
            "/settings?tab=payouts",
        ),
        (
            "409 Conflict",
            json!({ "code": "conflict", "error": "product changed since this proposal was published" }),
            "product changed since this proposal was published",
        ),
        ("403 Forbidden", json!({ "code": "forbidden" }), "app admin"),
        (
            "403 Forbidden",
            json!({ "code": "payments_unavailable" }),
            "Payments are not available for your account.",
        ),
        (
            "404 Not Found",
            json!({ "code": "not_found" }),
            "unavailable",
        ),
        (
            "500 Internal Server Error",
            json!({ "code": "internal", "error": TOKEN }),
            "500 Internal Server Error",
        ),
    ] {
        let result = run(
            &["approve", OFFER, "--json"],
            &[Exchange {
                request: &route,
                body: Some(json!({})),
                status,
                response,
            }],
        );
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(expected), "{stderr}");
        assert!(!stderr.contains(TOKEN));
        if status.starts_with("402") {
            assert!(stderr.contains("/settings?tab=billing"));
        }
    }
}
