//! App product management and publish proposal review.

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand, ValueEnum};
use reqwest::{Method, RequestBuilder, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{app_session::Session, http};

mod output;

/// Commands for an app's product catalog and pending publish proposals.
#[derive(Subcommand)]
pub(crate) enum ProductCommands {
    /// List the catalog and pending proposals
    List,
    /// Show pending proposals from maypop.toml
    Proposals,
    /// Approve a pending proposal. Overrides apply to offers
    Approve {
        proposal_id: Uuid,
        #[command(flatten)]
        edits: Edits,
    },
    /// Reject a pending proposal
    Reject { proposal_id: Uuid },
    /// Create a product
    Create {
        sku: String,
        #[arg(long)]
        name: String,
        #[arg(long, value_enum)]
        kind: Kind,
        /// Price in US cents
        #[arg(long)]
        price: i64,
        #[command(flatten)]
        tier: TierArgs,
    },
    /// Update a product's name, price, or subscription tier
    Update {
        product_id: Uuid,
        #[command(flatten)]
        edits: Edits,
    },
    /// Stop offering a product to new buyers
    Archive { product_id: Uuid },
    /// Offer an archived product again
    Restore { product_id: Uuid },
}

#[derive(Clone, Copy, Deserialize, Serialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    #[value(name = "one_time")]
    OneTime,
    Monthly,
}

#[derive(Args)]
pub(crate) struct TierArgs {
    /// Subscription group for a monthly product
    #[arg(long, requires = "rank")]
    group: Option<String>,
    /// Rank in the subscription group
    #[arg(long, requires = "group")]
    rank: Option<i16>,
}

impl TierArgs {
    fn value(self) -> Option<Tier> {
        let (group, rank) = self.group.zip(self.rank)?;
        Some(Tier { group, rank })
    }
}

#[derive(Deserialize, Serialize)]
struct Tier {
    group: String,
    rank: i16,
}

#[derive(Args)]
pub(crate) struct Edits {
    /// New product name
    #[arg(long)]
    name: Option<String>,
    /// New price in US cents
    #[arg(long)]
    price: Option<i64>,
    #[command(flatten)]
    tier: TierArgs,
    /// Remove the product from its subscription group
    #[arg(long, conflicts_with_all = ["group", "rank"])]
    clear_tier: bool,
}

impl Edits {
    fn body(self) -> Value {
        let mut body = json!({});
        if let Some(name) = self.name {
            body["name"] = json!(name);
        }
        if let Some(amount) = self.price {
            body["price"] = price(amount);
        }
        if self.clear_tier {
            body["tier"] = Value::Null;
        } else if let Some(tier) = self.tier.value() {
            body["tier"] = json!(tier);
        }
        body
    }
}

fn price(amount: i64) -> Value {
    json!({ "amount": amount, "currency": "usd" })
}

/// Execute an app product command and print its result.
pub(crate) async fn run(
    session: &Session,
    command: ProductCommands,
    json_output: bool,
) -> Result<()> {
    let base = format!(
        "{}/apps/{}/products",
        session.api_url.trim_end_matches('/'),
        session.app_id
    );
    let request = |method, suffix| session.http.request(method, format!("{base}{suffix}"));
    let get = |suffix| request(Method::GET, suffix);
    match command {
        ProductCommands::List => {
            let products = send(get("")).await?.json().await?;
            let proposals = send(get("/proposals")).await?.json().await?;
            output::list(products, proposals, json_output)
        }
        ProductCommands::Proposals => {
            let proposals = send(get("/proposals")).await?.json().await?;
            output::proposals(proposals, json_output)
        }
        ProductCommands::Approve { proposal_id, edits } => {
            let route = format!("/proposals/{proposal_id}/approve");
            let request = http::json(request(Method::POST, &route), &edits.body())?;
            print_product(request, json_output).await
        }
        ProductCommands::Reject { proposal_id } => {
            let route = format!("/proposals/{proposal_id}/reject");
            send(http::empty(request(Method::POST, &route))).await?;
            if json_output {
                output::print_json(&json!({ "id": proposal_id, "status": "rejected" }))
            } else {
                println!("Rejected proposal {proposal_id}.");
                Ok(())
            }
        }
        ProductCommands::Create {
            sku,
            name,
            kind,
            price: amount,
            tier,
        } => {
            let mut body =
                json!({ "sku": sku, "name": name, "kind": kind, "price": price(amount) });
            if let Some(tier) = tier.value() {
                body["tier"] = json!(tier);
            }
            let request = http::json(request(Method::POST, ""), &body)?;
            print_product(request, json_output).await
        }
        ProductCommands::Update { product_id, edits } => {
            let body = edits.body();
            if body == json!({}) {
                bail!("Specify --name, --price, --group and --rank, or --clear-tier.");
            }
            let route = format!("/{product_id}");
            let request = http::json(request(Method::PATCH, &route), &body)?;
            print_product(request, json_output).await
        }
        ProductCommands::Archive { product_id } => {
            let route = format!("/{product_id}/archive");
            print_product(http::empty(request(Method::POST, &route)), json_output).await
        }
        ProductCommands::Restore { product_id } => {
            let route = format!("/{product_id}/restore");
            print_product(http::empty(request(Method::POST, &route)), json_output).await
        }
    }
}

async fn print_product(request: RequestBuilder, json_output: bool) -> Result<()> {
    output::product(send(request).await?.json().await?, json_output)
}

async fn send(request: RequestBuilder) -> Result<reqwest::Response> {
    let response = request.send().await.context("Product request failed")?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let web = http::web_origin(response.url());
    let error: ApiError = response.json().await.unwrap_or_default();
    Err(error.into_failure(status, web.as_ref()))
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiError {
    #[serde(default)]
    code: String,
    error: Option<String>,
    billing_url: Option<String>,
    payouts_url: Option<String>,
}

impl ApiError {
    fn into_failure(self, status: StatusCode, web: Option<&Url>) -> anyhow::Error {
        match (self.code.as_str(), status) {
            (code @ ("plan_required" | "plan_lapsed"), _) => {
                let fallback = if code == "plan_lapsed" {
                    "The app owner's plan has ended. Renewing it turns selling back on."
                } else {
                    "A Pro plan is required."
                };
                let message = self.error.as_deref().unwrap_or(fallback);
                match self.billing_url {
                    Some(url) => {
                        let billing = settings_url(web, url);
                        anyhow!("{message} Billing: {billing}")
                    }
                    None => anyhow!("{message}"),
                }
            }
            ("payout_account_required", _) => {
                let message = "The app owner must set up payouts in Maypop Settings → Payouts.";
                match self.payouts_url {
                    Some(url) => anyhow!("{message} {}", settings_url(web, url)),
                    None => anyhow!("{message}"),
                }
            }
            ("payments_unavailable", _) => {
                anyhow!(
                    "{}",
                    self.error
                        .as_deref()
                        .unwrap_or("Payments are not available for your account.")
                )
            }
            (_, StatusCode::UNAUTHORIZED) => anyhow!("Sign in to Maypop with `maypop auth`."),
            (_, StatusCode::FORBIDDEN) => anyhow!("This action requires app admin access."),
            (_, StatusCode::NOT_FOUND) => {
                anyhow!("The app, product, or proposal is unavailable to this account.")
            }
            (_, StatusCode::BAD_REQUEST | StatusCode::CONFLICT) => match self.error {
                Some(message) => anyhow!("{message}"),
                None => anyhow!("Maypop returned {status}."),
            },
            _ => anyhow!("Maypop returned {status}."),
        }
    }
}

fn settings_url(web: Option<&Url>, url: String) -> String {
    web.filter(|_| url.starts_with('/') && !url.starts_with("//"))
        .and_then(|origin| origin.join(&url).ok())
        .map_or(url, |absolute| absolute.to_string())
}

#[cfg(test)]
mod tests;
