//! Offline checks of the access policies an app commits under `.maypop/`.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use maypop_policy_manifest::{
    MAX_POLICY_BYTES,
    drive_manifest::{self, DrivePolicyManifest},
    kv_manifest::{self, KvPolicyManifest},
};
use serde_json::json;

type ParseError = fn(&[u8]) -> Option<String>;

const POLICIES: [(&str, ParseError); 2] = [
    (kv_manifest::MANIFEST_PATH, |bytes| {
        KvPolicyManifest::from_file(bytes).err()
    }),
    (drive_manifest::MANIFEST_PATH, |bytes| {
        DrivePolicyManifest::from_file(bytes).err()
    }),
];

struct CheckedPolicy {
    path: &'static str,
    error: Option<String>,
}

/// Refuse the first step of a publish that Maypop would refuse at its last.
pub(crate) fn require_valid(app: &Path) -> Result<()> {
    refuse_invalid(&inspect(app)?)
}

/// `maypop policy check`: check the policies of the app around the working directory.
pub(crate) fn check(json: bool) -> Result<()> {
    let policies = inspect(&app_root(std::env::current_dir()?))?;
    let refusal = refuse_invalid(&policies);
    if json {
        let files: Vec<_> = policies
            .iter()
            .map(|policy| json!({"path": policy.path, "error": policy.error}))
            .collect();
        println!("{}", json!({"valid": refusal.is_ok(), "files": files}));
    } else if policies.is_empty() {
        println!("No policy files to check.");
    } else {
        for policy in policies.iter().filter(|policy| policy.error.is_none()) {
            println!("{} is valid.", policy.path);
        }
    }
    refusal
}

fn refuse_invalid(policies: &[CheckedPolicy]) -> Result<()> {
    let errors: Vec<_> = policies
        .iter()
        .filter_map(|policy| policy.error.as_deref())
        .collect();
    if !errors.is_empty() {
        bail!(errors.join("\n"));
    }
    Ok(())
}

fn inspect(app: &Path) -> Result<Vec<CheckedPolicy>> {
    let mut policies = Vec::new();
    for (path, parse_error) in POLICIES {
        let file = app.join(path);
        let Some(size) = committed_file_size(&file)? else {
            continue;
        };
        let error = if size > MAX_POLICY_BYTES {
            Some(format!("{path} is larger than {MAX_POLICY_BYTES} bytes"))
        } else {
            parse_error(&fs::read(&file).with_context(|| format!("could not read {path}"))?)
        };
        policies.push(CheckedPolicy { path, error });
    }
    Ok(policies)
}

/// `None` for a file Maypop would not find in the commit: Git stores a symlink
/// as its target's name, so a linked file or folder holds no policy.
fn committed_file_size(file: &Path) -> Result<Option<u64>> {
    let folder = file.parent().context("a policy file has a folder")?;
    let entry = |path: &Path| match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error).with_context(|| format!("could not read {}", path.display())),
    };
    if !entry(folder)?.is_some_and(|folder| folder.is_dir()) {
        return Ok(None);
    }
    Ok(entry(file)?
        .filter(fs::Metadata::is_file)
        .map(|file| file.len()))
}

/// The repository around `directory`, or `directory` itself outside one.
fn app_root(directory: PathBuf) -> PathBuf {
    directory
        .ancestors()
        .find(|ancestor| ancestor.join(".git").exists())
        .map(Path::to_path_buf)
        .unwrap_or(directory)
}
