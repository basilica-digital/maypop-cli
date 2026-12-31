//! `.maypop/drive-policy.json`: who may read and write which Drive files.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::policy_rule::{Audience, KeySegment, KvPolicyRole, validate_key_pattern};

const SCHEMA_VERSION: u32 = 1;
const MAX_RULES: usize = 128;
pub const MANIFEST_PATH: &str = ".maypop/drive-policy.json";
/// The largest file Drive takes, so the largest `maxBytes` a rule may name.
pub const MAX_UPLOAD_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", ts(rename = "DrivePolicyAction"))]
pub enum DrivePolicyAction {
    Read,
    Create,
    Update,
    Delete,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "source", rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", ts(rename = "DriveOwnerPredicate"))]
pub enum DriveOwnerPredicate {
    EntryAuthor,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", ts(rename = "DrivePolicyRule"))]
pub struct DrivePolicyRule {
    pub actions: Vec<DrivePolicyAction>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(as = "Option<Vec<KvPolicyRole>>", optional))]
    pub roles: Vec<KvPolicyRole>,
    pub name: String,
    #[serde(default)]
    pub owner: Option<DriveOwnerPredicate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub content_types: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub max_bytes: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::policy_rule::deserialize_sku"
    )]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub entitlement: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", ts(rename = "DrivePolicyMode"))]
pub enum DrivePolicyMode {
    #[serde(rename = "shared_app_data", alias = "shared_group_data")]
    Shared,
    #[serde(rename = "owner_private")]
    MemberPrivate,
    #[serde(
        rename = "everyone_reads_admins_write",
        alias = "group_read_admin_write",
        alias = "governed"
    )]
    MembersReadEditorsWrite,
    Advanced,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", ts(rename = "DrivePolicyManifest"))]
pub struct DrivePolicyManifest {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub mode: Option<DrivePolicyMode>,
    #[serde(default)]
    pub rules: Vec<DrivePolicyRule>,
}

impl DrivePolicyManifest {
    /// Parse and validate the committed file. The error names it.
    pub fn from_file(bytes: &[u8]) -> Result<Self, String> {
        let invalid =
            |error: String| format!("{MANIFEST_PATH} is not a valid drive policy: {error}");
        let manifest: Self =
            serde_json::from_slice(bytes).map_err(|error| invalid(error.to_string()))?;
        ValidatedDrivePolicy::validate(manifest.clone()).map_err(invalid)?;
        Ok(manifest)
    }

    pub fn expanded_rules(&self) -> Result<Vec<DrivePolicyRule>, String> {
        let Some(mode) = self.mode else {
            return Ok(self.rules.clone());
        };
        if mode == DrivePolicyMode::Advanced {
            return Ok(self.rules.clone());
        }
        if !self.rules.is_empty() {
            return Err("preset drive policies cannot also declare rules".into());
        }
        let members = vec![KvPolicyRole::User, KvPolicyRole::Admin, KvPolicyRole::Owner];
        let editors = vec![KvPolicyRole::Admin, KvPolicyRole::Owner];
        let read = vec![DrivePolicyAction::Read];
        let write = vec![
            DrivePolicyAction::Create,
            DrivePolicyAction::Update,
            DrivePolicyAction::Delete,
        ];
        let all = vec![
            DrivePolicyAction::Read,
            DrivePolicyAction::Create,
            DrivePolicyAction::Update,
            DrivePolicyAction::Delete,
        ];
        let guest_read = allow(read.clone(), vec![KvPolicyRole::Guest], "**");
        Ok(match mode {
            DrivePolicyMode::Shared => vec![allow(all, members, "**"), guest_read],
            DrivePolicyMode::MemberPrivate => {
                vec![allow(all, members, "private/{memberId}/**")]
            }
            DrivePolicyMode::MembersReadEditorsWrite => vec![
                allow(read, members, "**"),
                allow(write, editors, "**"),
                guest_read,
            ],
            DrivePolicyMode::Advanced => unreachable!("advanced handled above"),
        })
    }
}

fn allow(actions: Vec<DrivePolicyAction>, roles: Vec<KvPolicyRole>, name: &str) -> DrivePolicyRule {
    DrivePolicyRule {
        actions,
        roles,
        name: name.into(),
        owner: None,
        content_types: None,
        max_bytes: None,
        entitlement: None,
    }
}

/// One validated allow rule.
#[derive(Clone, Debug)]
pub struct DriveRule {
    pub actions: HashSet<DrivePolicyAction>,
    pub audience: Audience,
    pub name: Vec<KeySegment>,
    pub owner: Option<DriveOwnerPredicate>,
    pub content_types: Option<Vec<String>>,
    pub max_bytes: Option<i64>,
}

/// A manifest that passed structural and semantic validation.
#[derive(Clone, Debug)]
pub struct ValidatedDrivePolicy {
    rules: Vec<DriveRule>,
}

impl ValidatedDrivePolicy {
    pub fn validate(manifest: DrivePolicyManifest) -> Result<Self, String> {
        if manifest.schema_version != SCHEMA_VERSION {
            return Err(format!(
                "unsupported drive policy schema version {}",
                manifest.schema_version
            ));
        }
        let rules = manifest.expanded_rules()?;
        if rules.len() > MAX_RULES {
            return Err(format!("drive policy exceeds {MAX_RULES} rules"));
        }
        let rules = rules
            .into_iter()
            .enumerate()
            .map(|(index, rule)| validate_rule(index, rule))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { rules })
    }

    pub fn rules(&self) -> &[DriveRule] {
        &self.rules
    }

    pub fn into_rules(self) -> Vec<DriveRule> {
        self.rules
    }
}

fn validate_rule(index: usize, rule: DrivePolicyRule) -> Result<DriveRule, String> {
    if rule.actions.is_empty() {
        return Err(format!("drive policy rule {index} has no actions"));
    }
    let audience = Audience::from_rule(
        index,
        rule.roles,
        rule.entitlement,
        "drive policy",
        MANIFEST_PATH,
    )?;
    let name = validate_key_pattern(index, &rule.name).map_err(|error| {
        error
            .replace("KV policy", "drive policy")
            .replace("key pattern", "name pattern")
            .replace("key segment", "name segment")
    })?;
    if let Some(types) = &rule.content_types {
        if types.is_empty() || types.iter().any(|media| !valid_media_type(media)) {
            return Err(format!(
                "drive policy rule {index} contentTypes must be lowercase media types"
            ));
        }
    }
    if let Some(max_bytes) = rule.max_bytes {
        let Ok(max_bytes) = u64::try_from(max_bytes) else {
            return Err(format!(
                "drive policy rule {index} maxBytes must be a positive integer up to the upload cap"
            ));
        };
        if max_bytes == 0 || max_bytes > MAX_UPLOAD_BYTES {
            return Err(format!(
                "drive policy rule {index} maxBytes must be a positive integer up to the upload cap"
            ));
        }
    }
    Ok(DriveRule {
        actions: rule.actions.into_iter().collect(),
        audience,
        name,
        owner: rule.owner,
        content_types: rule.content_types,
        max_bytes: rule.max_bytes,
    })
}

fn valid_media_type(value: &str) -> bool {
    let Some((top, sub)) = value.split_once('/') else {
        return false;
    };
    let token = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(byte, b'+' | b'-' | b'.')
            })
    };
    token(top) && token(sub)
}
