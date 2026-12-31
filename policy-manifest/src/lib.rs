//! The access policies an app commits under `.maypop/`, and what makes one valid.
//! The CLI and the backend compile this source, so they accept the same files.
#![warn(unreachable_pub)]

pub mod drive_manifest;
pub mod kv_manifest;
pub mod policy_rule;

/// The largest policy file a publish reads.
pub const MAX_POLICY_BYTES: u64 = 256 * 1024;
