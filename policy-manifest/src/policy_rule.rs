//! What KV and Drive rules share: who a rule admits, and the paths it covers.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

const MAX_PATTERN_BYTES: usize = 1024;

/// Explicit roles accepted by a rule.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", ts(export, rename = "KvPolicyRole"))]
pub enum KvPolicyRole {
    Guest,
    User,
    Admin,
    Owner,
}

#[derive(Clone, Debug)]
pub enum Audience {
    Roles(HashSet<KvPolicyRole>),
    Sku(String),
}

impl Audience {
    pub fn from_rule(
        index: usize,
        roles: Vec<KvPolicyRole>,
        entitlement: Option<String>,
        label: &str,
        path: &str,
    ) -> Result<Self, String> {
        match (roles.is_empty(), entitlement) {
            (false, None) => Ok(Self::Roles(roles.into_iter().collect())),
            (true, Some(sku)) if valid_sku(&sku) => Ok(Self::Sku(sku)),
            (true, Some(_)) => Err(format!("{path} rule {index} has an invalid entitlement")),
            _ => Err(format!(
                "{label} rule {index} must name either roles or an entitlement"
            )),
        }
    }
}

#[derive(Clone, Debug)]
pub enum KeySegment {
    Literal(String),
    Any,
    MemberId,
    Rest,
}

pub fn validate_key_pattern(index: usize, pattern: &str) -> Result<Vec<KeySegment>, String> {
    if pattern.is_empty() || pattern.len() > MAX_PATTERN_BYTES {
        return Err(format!(
            "KV policy rule {index} has an invalid key pattern length"
        ));
    }

    let segments = pattern.split('/').collect::<Vec<_>>();
    let segment_count = segments.len();
    segments
        .into_iter()
        .enumerate()
        .map(|(segment_index, segment)| match segment {
            "" | "." | ".." => Err(format!(
                "KV policy rule {index} has an empty or traversal key segment"
            )),
            "*" => Ok(KeySegment::Any),
            "**" if segment_index + 1 == segment_count => Ok(KeySegment::Rest),
            "**" => Err(format!(
                "KV policy rule {index} uses ** before the final segment"
            )),
            "{memberId}" => Ok(KeySegment::MemberId),
            literal
                if literal.chars().any(char::is_control)
                    || literal.contains('{')
                    || literal.contains('}') =>
            {
                Err(format!(
                    "KV policy rule {index} has an invalid literal key segment"
                ))
            }
            literal => Ok(KeySegment::Literal(literal.to_string())),
        })
        .collect()
}

pub fn valid_sku(sku: &str) -> bool {
    let mut chars = sku.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    sku.len() <= 64
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_' | '-')
        })
}

pub fn deserialize_sku<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(sku)) => Some(sku),
        Some(_) => Some(String::new()),
    })
}
