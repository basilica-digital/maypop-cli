use super::*;

fn integration(id: &str, name: &str) -> AppIntegration {
    AppIntegration {
        id: id.into(),
        app_id: "app".into(),
        name: name.into(),
        auth_kind: "headers".into(),
        needs_reauth: false,
        toolkit_slug: None,
        logo_url: None,
        account: None,
        linked_by: "user".into(),
    }
}

#[test]
fn integration_selectors_prefer_ids_and_accept_unique_names() {
    let items = [
        integration("alpha", "Search"),
        integration("search", "Other"),
    ];

    assert_eq!(select(&items, "search").unwrap().name, "Other");
    assert_eq!(select(&items, "SEARCH").unwrap().id, "alpha");
}

#[test]
fn duplicate_names_require_an_id() {
    let items = [integration("one", "Search"), integration("two", "search")];

    assert!(
        select(&items, "SEARCH")
            .unwrap_err()
            .to_string()
            .contains("use its ID")
    );
}

#[test]
fn header_bindings_require_two_names() {
    assert_eq!(
        parse_header_binding(" Authorization = MCP_TOKEN ").unwrap(),
        ("Authorization", "MCP_TOKEN")
    );
    assert!(parse_header_binding("Authorization").is_err());
    assert!(parse_header_binding("=MCP_TOKEN").is_err());
}

#[test]
fn tool_arguments_must_be_a_json_object() {
    assert_eq!(
        parse_arguments(r#"{"query":"maypop"}"#).unwrap()["query"],
        "maypop"
    );
    assert!(
        parse_arguments("[]")
            .unwrap_err()
            .to_string()
            .contains("object")
    );
    assert!(
        parse_arguments("not-json")
            .unwrap_err()
            .to_string()
            .contains("invalid JSON")
    );
}

#[test]
fn tool_level_errors_make_the_cli_command_fail() {
    assert!(
        ensure_call_succeeded(&json!({
            "isError": true,
            "content": [{ "type": "text", "text": "upstream failure" }]
        }))
        .unwrap_err()
        .to_string()
        .contains("returned an error")
    );
    assert!(ensure_call_succeeded(&json!({ "content": [] })).is_ok());
}
