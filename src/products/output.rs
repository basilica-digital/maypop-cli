//! Human-readable catalog and proposal summaries, plus machine-readable output.

use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Kind, Tier};

#[derive(Deserialize)]
struct Offer {
    sku: String,
    name: String,
    kind: Kind,
    price: Price,
    tier: Option<Tier>,
}

#[derive(Deserialize)]
struct Price {
    amount: i64,
    currency: String,
}

#[derive(Deserialize)]
struct Product {
    id: Uuid,
    sale: SaleState,
    #[serde(flatten)]
    offer: Offer,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SaleState {
    OnSale,
    Archived,
    SellerNeedsPro,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Proposal {
    id: Uuid,
    source_version: i32,
    source_commit_sha: Option<String>,
    action: Action,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Action {
    Offer { product: Offer },
    Archive { product: Offer },
}

pub(super) fn print_json(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub(super) fn list(products: Value, pending: Value, json_output: bool) -> Result<()> {
    if json_output {
        return print_json(&json!({ "products": products, "proposals": pending }));
    }
    let products: Vec<Product> = serde_json::from_value(products)?;
    let pending: Vec<Proposal> = serde_json::from_value(pending)?;
    println!("Products");
    if products.is_empty() {
        println!("  No products.");
    }
    for product in products {
        print_product(product);
    }
    println!();
    print_proposals(pending);
    Ok(())
}

pub(super) fn proposals(pending: Value, json_output: bool) -> Result<()> {
    if json_output {
        return print_json(&pending);
    }
    print_proposals(serde_json::from_value(pending)?);
    Ok(())
}

pub(super) fn product(value: Value, json_output: bool) -> Result<()> {
    if json_output {
        return print_json(&value);
    }
    print_product(serde_json::from_value(value)?);
    Ok(())
}

fn print_product(product: Product) {
    let status = match product.sale {
        SaleState::OnSale => "On sale",
        SaleState::Archived => "Archived",
        SaleState::SellerNeedsPro => "Off sale · owner needs Pro",
    };
    println!("  {} · {} · {status}", product.id, describe(product.offer));
}

fn print_proposals(pending: Vec<Proposal>) {
    println!("Pending proposals");
    if pending.is_empty() {
        println!("  No pending proposals.");
    }
    for proposal in pending {
        let (action, product) = match proposal.action {
            Action::Offer { product } => ("Offer", product),
            Action::Archive { product } => ("Archive", product),
        };
        println!("  {} · {action} · {}", proposal.id, describe(product));
        match proposal.source_commit_sha {
            Some(sha) => println!("    Version {} · commit {sha}", proposal.source_version),
            None => println!("    Proposed in Studio"),
        }
    }
}

fn describe(offer: Offer) -> String {
    let Price { amount, currency } = offer.price;
    let currency = currency.to_ascii_uppercase();
    let schedule = match offer.kind {
        Kind::OneTime => "one-time",
        Kind::Monthly => "monthly",
    };
    let tier = offer
        .tier
        .map(|tier| format!(" · tier {} (rank {})", tier.group, tier.rank))
        .unwrap_or_default();
    format!(
        "{:?} ({}) · {currency} {}.{:02} {schedule}{tier}",
        offer.name,
        offer.sku,
        amount / 100,
        amount % 100,
    )
}
