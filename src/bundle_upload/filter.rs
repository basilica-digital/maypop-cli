//! Top-level names skipped when collecting a client bundle directory.

use std::ffi::OsStr;

const LOCAL_ONLY_NAMES: &[&str] = &[
    ".git",
    ".maypop",
    "node_modules",
    "functions",
    "maypop.toml",
    "package.json",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "tsconfig.json",
    ".env",
];

pub(super) fn is_local_only_name(name: &OsStr) -> bool {
    name.to_str().is_some_and(|s| LOCAL_ONLY_NAMES.contains(&s))
        || name.to_string_lossy().starts_with(".env.")
}
