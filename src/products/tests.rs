use super::*;

#[test]
fn product_plan_refusals_link_to_billing_on_the_matching_web_origin() {
    let api = Url::parse("https://api.dev.maypop.ai/apps/example/products").unwrap();
    let web = http::web_origin(&api).unwrap();
    for (billing, expected) in [
        (
            "/settings?tab=billing",
            "https://dev.maypop.ai/settings?tab=billing",
        ),
        (
            "https://app.maypop.ai/pricing",
            "https://app.maypop.ai/pricing",
        ),
    ] {
        let refusal = ApiError {
            code: "plan_required".into(),
            billing_url: Some(billing.into()),
            ..ApiError::default()
        };
        let message = refusal
            .into_failure(StatusCode::PAYMENT_REQUIRED, Some(&web))
            .to_string();
        assert!(message.ends_with(expected), "{message}");
    }
}

#[test]
fn payout_refusal_links_to_settings_on_the_matching_web_origin() {
    let web = Url::parse("https://dev.maypop.ai/").unwrap();
    let refusal: ApiError = serde_json::from_value(json!({
        "code": "payout_account_required",
        "payoutsUrl": "/settings?tab=payouts",
    }))
    .unwrap();
    let message = refusal
        .into_failure(StatusCode::CONFLICT, Some(&web))
        .to_string();
    assert!(message.contains("https://dev.maypop.ai/settings?tab=payouts"));
}
