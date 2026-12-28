//! Product declarations shared by the CLI and the publishing API.
#![warn(unreachable_pub)]

pub mod discovery;

use std::collections::HashSet;

use toml_edit::{DocumentMut, Item, TableLike};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// How the customer pays for a declared product.
pub enum Kind {
    OneTime,
    Monthly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// A monthly product’s position in a plan group.
pub struct Tier {
    pub group: String,
    pub rank: i16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// A product declared in the project catalog.
pub struct Product {
    pub sku: String,
    pub name: String,
    pub kind: Kind,
    pub price: i64,
    pub tier: Option<Tier>,
}

/// Read and validate declarations from a parsed project manifest.
pub fn parse(document: &DocumentMut) -> Result<Option<Vec<Product>>, String> {
    let Some(products) = document.get("products") else {
        return Ok(None);
    };
    if products.as_array().is_some_and(toml_edit::Array::is_empty) {
        return Ok(Some(Vec::new()));
    }
    let tables = products
        .as_array_of_tables()
        .ok_or("products must use [[products]] tables or an empty array")?;
    let mut skus = HashSet::new();
    let mut ranks = HashSet::new();
    tables
        .iter()
        .enumerate()
        .map(|(index, table)| {
            let product = parse_product(table)
                .map_err(|error| format!("products[{}]: {error}", index + 1))?;
            if !skus.insert(product.sku.clone()) {
                return Err(format!("duplicate product SKU {}", product.sku));
            }
            if let Some(tier) = &product.tier {
                if !ranks.insert((tier.group.clone(), tier.rank)) {
                    return Err(format!(
                        "duplicate rank {} in tier group {}",
                        tier.rank, tier.group
                    ));
                }
            }
            Ok(product)
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn parse_product(table: &dyn TableLike) -> Result<Product, String> {
    let sku = identifier(table, "sku")?;
    let name = string(table, "name")?.trim();
    if !(1..=120).contains(&name.chars().count()) {
        return Err("name must be 1 to 120 characters".into());
    }
    let kind = match string(table, "kind")? {
        "one_time" => Kind::OneTime,
        "monthly" => Kind::Monthly,
        _ => return Err("kind must be one_time or monthly".into()),
    };
    let price = bounded_integer(table, "price", 99..=99_999)?;
    let tier = table
        .get("tier")
        .map(|item| -> Result<Tier, String> {
            if kind != Kind::Monthly {
                return Err("only monthly products can have a tier".into());
            }
            let tier = item.as_table_like().ok_or("tier must be a table")?;
            Ok(Tier {
                group: identifier(tier, "group")?,
                rank: bounded_integer(tier, "rank", 1..=100)? as i16,
            })
        })
        .transpose()?;
    Ok(Product {
        sku,
        name: name.into(),
        kind,
        price,
        tier,
    })
}

fn string<'a>(table: &'a dyn TableLike, field: &str) -> Result<&'a str, String> {
    table
        .get(field)
        .and_then(Item::as_str)
        .ok_or_else(|| format!("{field} must be a string"))
}

fn identifier(table: &dyn TableLike, field: &str) -> Result<String, String> {
    let value = string(table, field)?;
    let alphanumeric = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    if value.len() > 64
        || !value.bytes().next().is_some_and(alphanumeric)
        || !value
            .bytes()
            .all(|byte| alphanumeric(byte) || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(format!("{field} must match ^[a-z0-9][a-z0-9._-]{{0,63}}$"));
    }
    Ok(value.into())
}

fn bounded_integer(
    table: &dyn TableLike,
    field: &str,
    range: std::ops::RangeInclusive<i64>,
) -> Result<i64, String> {
    table
        .get(field)
        .and_then(Item::as_integer)
        .filter(|value| range.contains(value))
        .ok_or_else(|| {
            format!(
                "{field} must be an integer between {} and {}",
                range.start(),
                range.end()
            )
        })
}

/// Read declarations directly from the committed TOML text.
pub fn parse_text(source: &str) -> Result<Option<Vec<Product>>, String> {
    let document = source
        .parse::<DocumentMut>()
        .map_err(|error| error.message().to_owned())?;
    parse(&document)
}

/// Outcome of rewriting a single product's price in `maypop.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProductPriceEdit {
    Updated(String),
    AlreadySet,
    NotDeclared,
}

/// Update `price` on the `[[products]]` entry matching `sku` in place while
/// preserving existing TOML comments and formatting.
pub fn with_product_price(source: &str, sku: &str, price: i64) -> Result<ProductPriceEdit, String> {
    if !(99..=99_999).contains(&price) {
        return Err("price must be an integer between 99 and 99999".into());
    }
    let mut document = source
        .parse::<DocumentMut>()
        .map_err(|error| error.message().to_owned())?;
    let Some(products) = document.get_mut("products") else {
        return Ok(ProductPriceEdit::NotDeclared);
    };
    if products.as_array().is_some_and(toml_edit::Array::is_empty) {
        return Ok(ProductPriceEdit::NotDeclared);
    }
    let tables = products
        .as_array_of_tables_mut()
        .ok_or("products must use [[products]] tables or an empty array")?;
    let Some(target) = tables
        .iter_mut()
        .find(|table| table.get("sku").and_then(Item::as_str) == Some(sku))
    else {
        return Ok(ProductPriceEdit::NotDeclared);
    };
    if target.get("price").and_then(Item::as_integer) == Some(price) {
        return Ok(ProductPriceEdit::AlreadySet);
    }
    let Some(slot) = target.get_mut("price") else {
        return Err(format!("product {sku} has no price field"));
    };
    let Some(existing) = slot.as_value() else {
        return Err(format!("product {sku} price is not a value"));
    };
    let decor = existing.decor().clone();
    let mut next = toml_edit::Value::from(price);
    *next.decor_mut() = decor;
    *slot = Item::Value(next);
    let updated = document.to_string();
    parse_text(&updated)?;
    Ok(ProductPriceEdit::Updated(updated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_product_price_updates_matching_sku_and_preserves_comments() {
        let source = r#"# App manifest
name = "Quiz"

[[products]]
sku = "starter"
name = "Starter"
kind = "one_time"
price = 299 # launch price

[[products]]
sku = "pro"
name = "Pro"
kind = "monthly"
price = 499 # current price
"#;
        let ProductPriceEdit::Updated(updated) = with_product_price(source, "pro", 799).unwrap()
        else {
            panic!("expected updated manifest");
        };
        assert!(updated.contains("price = 299 # launch price"));
        assert!(updated.contains("price = 799 # current price"));
        let parsed = parse_text(&updated).unwrap().unwrap();
        assert_eq!(parsed[0].price, 299);
        assert_eq!(parsed[1].price, 799);
        assert_eq!(
            with_product_price(&updated, "pro", 799).unwrap(),
            ProductPriceEdit::AlreadySet
        );
        assert_eq!(
            with_product_price(&updated, "missing", 799).unwrap(),
            ProductPriceEdit::NotDeclared
        );
        assert_eq!(
            with_product_price("name = \"NoProducts\"\n", "pro", 799).unwrap(),
            ProductPriceEdit::NotDeclared
        );
        assert!(with_product_price(source, "pro", 50).is_err());
    }
}
