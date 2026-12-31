//! `.maypop/kv-policy.json`: who may read, write and sync which KV keys.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::policy_rule::{Audience, KeySegment, KvPolicyRole, validate_key_pattern};

pub const MANIFEST_PATH: &str = ".maypop/kv-policy.json";
const POLICY_SCHEMA_VERSION: u32 = 1;
const MAX_RULES: usize = 128;
const MAX_OWNER_POINTER_BYTES: usize = 256;
const MAX_OWNER_POINTER_SEGMENTS: usize = 8;

/// One independently authorized KV operation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", ts(export, rename = "KvPolicyAction"))]
pub enum KvPolicyAction {
    Read,
    Create,
    Update,
    Delete,
    /// Row visibility in pulls and subscription-backed replica updates.
    Sync,
}

/// Row ownership constraint applied in addition to role and key matching.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "source", rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", ts(export, rename = "KvOwnerPredicate"))]
pub enum KvOwnerPredicate {
    /// Match the signed-in person who created the record.
    EntryAuthor,
    /// Match a JSON string field to the caller's app-facing member id.
    JsonPointer { pointer: String },
}

/// One allow rule. There is no deny rule: no matching allow means deny.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", ts(export, rename = "KvPolicyRule"))]
pub struct KvPolicyRule {
    pub actions: Vec<KvPolicyAction>,
    /// Who the rule admits. Exactly one of `roles` and `entitlement` is set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(as = "Option<Vec<KvPolicyRole>>", optional))]
    pub roles: Vec<KvPolicyRole>,
    /// Slash-segment pattern with literals, `*`, terminal `**`, and
    /// `{memberId}`.
    pub key: String,
    #[serde(default)]
    pub owner: Option<KvOwnerPredicate>,
    /// A SKU instead of roles: the rule admits any signed-in caller who holds it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::policy_rule::deserialize_sku"
    )]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub entitlement: Option<String>,
}

/// Preset access rules. The group-named spellings stay accepted on read
/// because stored app manifests use them.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", ts(export, rename = "KvPolicyMode"))]
pub enum KvPolicyMode {
    /// Every member reads and writes every key; guests read.
    #[serde(rename = "shared_app_data", alias = "shared_group_data")]
    Shared,
    /// Each member owns `private/{memberId}/**` and sees nothing else; a
    /// guest matches no member folder.
    #[serde(rename = "owner_private")]
    MemberPrivate,
    /// Every member reads every key and guests read too; only editors and
    /// admins write.
    #[serde(
        rename = "everyone_reads_admins_write",
        alias = "group_read_admin_write",
        alias = "governed"
    )]
    MembersReadEditorsWrite,
    /// The explicit rule language, for what no preset can say.
    Advanced,
}

/// Versioned policy manifest validated before it can enter rollout.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", ts(export, rename = "KvPolicyManifest"))]
pub struct KvPolicyManifest {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub mode: Option<KvPolicyMode>,
    #[serde(default)]
    pub rules: Vec<KvPolicyRule>,
}

impl KvPolicyManifest {
    /// Parse and validate the committed file. The error names it.
    pub fn from_file(bytes: &[u8]) -> Result<Self, String> {
        let invalid = |error: String| format!("{MANIFEST_PATH} is not a valid KV policy: {error}");
        let manifest: Self =
            serde_json::from_slice(bytes).map_err(|error| invalid(error.to_string()))?;
        ValidatedKvPolicy::validate(manifest.clone()).map_err(invalid)?;
        Ok(manifest)
    }

    pub fn expanded_rules(&self) -> Result<Vec<KvPolicyRule>, String> {
        let Some(mode) = self.mode else {
            // A manifest with no mode is the explicit rule language.
            return Ok(self.rules.clone());
        };
        if mode == KvPolicyMode::Advanced {
            return Ok(self.rules.clone());
        }
        if !self.rules.is_empty() {
            return Err("preset KV policies cannot also declare rules".into());
        }

        let member_roles = vec![KvPolicyRole::User, KvPolicyRole::Admin, KvPolicyRole::Owner];
        let admin_roles = vec![KvPolicyRole::Admin, KvPolicyRole::Owner];
        let read = vec![KvPolicyAction::Read, KvPolicyAction::Sync];
        let write = vec![
            KvPolicyAction::Create,
            KvPolicyAction::Update,
            KvPolicyAction::Delete,
        ];
        let all = vec![
            KvPolicyAction::Read,
            KvPolicyAction::Create,
            KvPolicyAction::Update,
            KvPolicyAction::Delete,
            KvPolicyAction::Sync,
        ];
        // A guest — a reader, typically someone holding the app's link — gets
        // the SAME read as a member on the shared keys, and never a write.
        // This is the platform default: a shared app's data is meant to be
        // visible to whoever the link reaches. `MemberPrivate` needs no guest
        // rule — a guest's `{memberId}` matches nothing, so per-member private
        // data stays hidden.
        let guest_read_rule = rule(read.clone(), vec![KvPolicyRole::Guest], "**");
        Ok(match mode {
            KvPolicyMode::Shared => vec![rule(all, member_roles, "**"), guest_read_rule],
            KvPolicyMode::MemberPrivate => {
                vec![rule(all, member_roles, "private/{memberId}/**")]
            }
            KvPolicyMode::MembersReadEditorsWrite => vec![
                rule(read, member_roles, "**"),
                rule(write, admin_roles, "**"),
                guest_read_rule,
            ],
            KvPolicyMode::Advanced => unreachable!("advanced handled above"),
        })
    }
}

fn rule(actions: Vec<KvPolicyAction>, roles: Vec<KvPolicyRole>, key: &str) -> KvPolicyRule {
    KvPolicyRule {
        actions,
        roles,
        key: key.into(),
        owner: None,
        entitlement: None,
    }
}

/// One validated allow rule.
#[derive(Clone, Debug)]
pub struct KvRule {
    pub actions: HashSet<KvPolicyAction>,
    pub audience: Audience,
    pub key: Vec<KeySegment>,
    pub owner: Option<KvOwnerPredicate>,
}

/// A manifest that passed structural and semantic validation.
#[derive(Clone, Debug)]
pub struct ValidatedKvPolicy {
    rules: Vec<KvRule>,
}

impl ValidatedKvPolicy {
    pub fn validate(manifest: KvPolicyManifest) -> Result<Self, String> {
        if manifest.schema_version != POLICY_SCHEMA_VERSION {
            return Err(format!(
                "unsupported KV policy schema version {}",
                manifest.schema_version
            ));
        }
        let rules = manifest.expanded_rules()?;
        if rules.len() > MAX_RULES {
            return Err(format!("KV policy exceeds {MAX_RULES} rules"));
        }

        let rules = rules
            .into_iter()
            .enumerate()
            .map(|(index, rule)| validate_rule(index, rule))
            .collect::<Result<_, _>>()?;
        Ok(Self { rules })
    }

    pub fn into_rules(self) -> Vec<KvRule> {
        self.rules
    }
}

fn validate_rule(index: usize, rule: KvPolicyRule) -> Result<KvRule, String> {
    if rule.actions.is_empty() {
        return Err(format!("KV policy rule {index} has no actions"));
    }
    let audience = Audience::from_rule(
        index,
        rule.roles,
        rule.entitlement,
        "KV policy",
        MANIFEST_PATH,
    )?;
    let actions = rule.actions.into_iter().collect::<HashSet<_>>();
    let key = validate_key_pattern(index, &rule.key)?;
    if let Some(KvOwnerPredicate::JsonPointer { pointer }) = &rule.owner {
        validate_owner_pointer(index, pointer)?;
    }
    Ok(KvRule {
        actions,
        audience,
        key,
        owner: rule.owner,
    })
}

fn validate_owner_pointer(index: usize, pointer: &str) -> Result<(), String> {
    if pointer.is_empty()
        || !pointer.starts_with('/')
        || pointer.len() > MAX_OWNER_POINTER_BYTES
        || pointer.split('/').skip(1).count() > MAX_OWNER_POINTER_SEGMENTS
    {
        return Err(format!(
            "KV policy rule {index} has an invalid owner JSON pointer"
        ));
    }
    for segment in pointer.split('/').skip(1) {
        if segment.is_empty() {
            return Err(format!(
                "KV policy rule {index} has an empty owner JSON pointer segment"
            ));
        }
        let mut chars = segment.chars();
        while let Some(ch) = chars.next() {
            if ch == '~' && !matches!(chars.next(), Some('0' | '1')) {
                return Err(format!(
                    "KV policy rule {index} has an invalid JSON pointer escape"
                ));
            }
        }
    }
    Ok(())
}
