//! Project configuration and framework-specific production build adapters.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    fmt,
    fs::OpenOptions,
    io::Write,
    path::{Component, Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use serde_json::Value;
use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::bundle_upload::Routing;

const CONFIG_FILE: &str = "maypop.toml";
const USERNS_BWRAP: &str = "/usr/local/bin/maypop-userns-bwrap";

#[cfg(test)]
thread_local! {
    static USERNS_BWRAP_PATH: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// What the Maypop SDK (1.3 or later) keeps for one machine, as patterns in
/// `.maypop/.gitignore`. `kv-policy.json` and `publish/` stay committed, since
/// the platform reads them from the app's source.
const MAYPOP_LOCAL_PATTERNS: &[&str] = &["/local/"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Framework {
    Auto,
    Vite,
    Next,
    Rsbuild,
    Static,
}

impl Framework {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "auto" => Ok(Self::Auto),
            "vite" => Ok(Self::Vite),
            "next" => Ok(Self::Next),
            "rsbuild" => Ok(Self::Rsbuild),
            "static" => Ok(Self::Static),
            _ => bail!("unknown build.framework {value:?} in maypop.toml"),
        }
    }
}

impl fmt::Display for Framework {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Auto => "auto",
            Self::Vite => "vite",
            Self::Next => "next",
            Self::Rsbuild => "rsbuild",
            Self::Static => "static",
        })
    }
}

#[derive(Debug)]
struct ProjectConfig {
    build: BuildConfig,
}

/// App metadata that can be applied explicitly with `maypop app apply`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ContentRating {
    #[default]
    General,
    Mature,
}

impl ContentRating {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "general" => Ok(Self::General),
            "mature" => Ok(Self::Mature),
            _ => bail!("maypop.toml app.content_rating must be general or mature, got {value:?}"),
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Mature => "mature",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct AppConfig {
    pub(crate) languages: Option<Vec<String>>,
    pub(crate) language_neutral: Option<bool>,
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) visibility: Option<String>,
    pub(crate) link_access: Option<String>,
    pub(crate) allow_remixing: Option<bool>,
    pub(crate) remix_only: Option<bool>,
    pub(crate) orientation: Option<String>,
    pub(crate) content_rating: Option<ContentRating>,
    pub(crate) tags: Option<Vec<String>>,
    pub(crate) thumbnail: Option<PathBuf>,
}

#[derive(Debug)]
struct BuildConfig {
    framework: Framework,
    command: Option<Vec<String>>,
    output: Option<PathBuf>,
    entry: Option<String>,
}

/// A resolved framework build ready to execute and upload.
pub(crate) struct BuildPlan {
    pub(crate) framework: String,
    pub(crate) output_directory: PathBuf,
    pub(crate) entry: String,
    pub(crate) routing: Routing,
}

/// A parsed, validated framework build configuration before running its command.
pub(crate) struct ResolvedBuild {
    framework: Framework,
    command: Option<Vec<String>>,
    output: PathBuf,
    entry: String,
    routing: Routing,
}

impl ResolvedBuild {
    pub(crate) fn output_path(&self) -> &Path {
        &self.output
    }
}

/// Network policy for a sandboxed build command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BuildNetwork {
    Shared,
    Isolated,
}

/// Resolve the configured adapter, command, and output paths without building yet.
pub(crate) fn resolve_build(repository: &Path) -> Result<ResolvedBuild> {
    let config = load_config(repository)?;
    let framework = match config.build.framework {
        Framework::Auto => detect_framework(repository)?.context(
            "could not detect Vite, Next.js, or Rsbuild; set build.framework in maypop.toml",
        )?,
        framework => framework,
    };
    let defaults = adapter(framework, repository)?;
    let command = config.build.command.or(defaults.command);
    if command.as_ref().is_some_and(Vec::is_empty) {
        bail!("build.command in maypop.toml cannot be empty");
    }
    let output = config.build.output.unwrap_or(defaults.output);
    require_safe_relative_path(&output, "build.output")?;
    let entry = config.build.entry.unwrap_or_else(|| "index.html".into());
    require_safe_relative_path(Path::new(&entry), "build.entry")?;

    Ok(ResolvedBuild {
        framework,
        command,
        output,
        entry,
        routing: defaults.routing,
    })
}

/// Run the resolved build command (if any) and validate its output directory.
pub(crate) fn execute_build(
    repository: &Path,
    resolved: &ResolvedBuild,
    sandbox_build: bool,
) -> Result<BuildPlan> {
    if let Some(command) = &resolved.command {
        let (program, args) = command
            .split_first()
            .context("build.command in maypop.toml cannot be empty")?;
        println!("Building with {}...", command.join(" "));
        let network = build_network_for_framework(resolved.framework);
        let status = sandboxed_build(program, args, repository, sandbox_build, network)?
            .status()
            .with_context(|| format!("could not run {program}"))?;
        if !status.success() {
            bail!("{} build failed with {status}", resolved.framework);
        }
    }
    validate_output(repository, resolved)
}

/// Verify that the resolved output directory stays inside the repository and contains its entry
/// file.
pub(crate) fn validate_output(repository: &Path, resolved: &ResolvedBuild) -> Result<BuildPlan> {
    let output_directory = repository.join(&resolved.output);
    if !output_directory.is_dir() {
        if resolved.framework == Framework::Next && repository.join(".next").exists() {
            bail!(
                "Next.js produced .next but no {}; set output: \"export\" in next.config and run publish again",
                resolved.output.display()
            );
        }
        bail!(
            "{} build output {} does not exist; override build.output in maypop.toml if needed",
            resolved.framework,
            resolved.output.display()
        );
    }
    let root = std::fs::canonicalize(repository)?;
    let output_directory = std::fs::canonicalize(&output_directory)?;
    if !output_directory.starts_with(&root) {
        bail!("build.output must stay inside the Git repository");
    }
    if !output_directory.join(&resolved.entry).is_file() {
        bail!(
            "{} build output does not contain {}",
            output_directory.display(),
            resolved.entry
        );
    }

    Ok(BuildPlan {
        framework: resolved.framework.to_string(),
        output_directory,
        entry: resolved.entry.clone(),
        routing: resolved.routing,
    })
}

struct AdapterDefaults {
    command: Option<Vec<String>>,
    output: PathBuf,
    routing: Routing,
}

fn adapter(framework: Framework, repository: &Path) -> Result<AdapterDefaults> {
    let build_command = || package_manager(repository).build_command();
    Ok(match framework {
        Framework::Vite | Framework::Rsbuild => AdapterDefaults {
            command: Some(build_command()),
            output: PathBuf::from("dist"),
            routing: Routing::Spa,
        },
        Framework::Next => AdapterDefaults {
            command: Some(build_command()),
            output: PathBuf::from("out"),
            routing: Routing::StaticPages,
        },
        Framework::Static => AdapterDefaults {
            command: None,
            output: PathBuf::from("."),
            routing: Routing::Spa,
        },
        Framework::Auto => bail!("auto must be resolved before selecting an adapter"),
    })
}

fn load_config(repository: &Path) -> Result<ProjectConfig> {
    let path = repository.join(CONFIG_FILE);
    let document = read_document(&path)?;
    let build = document
        .get("build")
        .and_then(toml_edit::Item::as_table)
        .context("maypop.toml must contain a [build] table")?;
    let framework = build
        .get("framework")
        .and_then(toml_edit::Item::as_str)
        .context("maypop.toml build.framework must be a string")?;
    let command = build
        .get("command")
        .map(|item| {
            let values = item
                .as_array()
                .context("maypop.toml build.command must be an array of strings")?;
            values
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_string)
                        .context("maypop.toml build.command must contain only strings")
                })
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    let string_path = |name: &str| -> Result<Option<String>> {
        build
            .get(name)
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .with_context(|| format!("maypop.toml build.{name} must be a string"))
            })
            .transpose()
    };
    Ok(ProjectConfig {
        build: BuildConfig {
            framework: Framework::parse(framework)?,
            command,
            output: string_path("output")?.map(PathBuf::from),
            entry: string_path("entry")?,
        },
    })
}

fn detect_framework(repository: &Path) -> Result<Option<Framework>> {
    let package_path = repository.join("package.json");
    if package_path.is_file() {
        let package: Value = serde_json::from_slice(&std::fs::read(&package_path)?)
            .with_context(|| format!("invalid {}", package_path.display()))?;
        if has_dependency(&package, "next") {
            return Ok(Some(Framework::Next));
        }
        if has_dependency(&package, "@rsbuild/core") {
            return Ok(Some(Framework::Rsbuild));
        }
        if has_dependency(&package, "vite") {
            return Ok(Some(Framework::Vite));
        }
    }
    Ok(repository
        .join("index.html")
        .is_file()
        .then_some(Framework::Static))
}

fn has_dependency(package: &Value, name: &str) -> bool {
    ["dependencies", "devDependencies"]
        .into_iter()
        .filter_map(|field| package.get(field)?.as_object())
        .any(|dependencies| dependencies.contains_key(name))
}

#[derive(Clone, Copy)]
enum PackageManager {
    Pnpm,
    Npm,
    Yarn,
    Bun,
}

impl PackageManager {
    fn build_command(self) -> Vec<String> {
        match self {
            Self::Pnpm => strings(&["pnpm", "run", "build"]),
            Self::Npm => strings(&["npm", "run", "build"]),
            Self::Yarn => strings(&["yarn", "build"]),
            Self::Bun => strings(&["bun", "run", "build"]),
        }
    }
}

pub(crate) fn dev(args: Vec<String>) -> anyhow::Result<()> {
    crate::functions::build_local(false)?;
    let manager = package_manager(&std::env::current_dir()?);
    let mut command = std::process::Command::new(match manager {
        PackageManager::Pnpm => "pnpm",
        PackageManager::Yarn => "yarn",
        PackageManager::Bun => "bun",
        PackageManager::Npm => "npm",
    });
    crate::credentials::strip_credentials(&mut command);
    command.args(["run", "dev"]);
    if matches!(manager, PackageManager::Npm) {
        command.arg("--");
    }
    anyhow::ensure!(command.args(args).status()?.success(), "dev server failed");
    Ok(())
}

fn package_manager(repository: &Path) -> PackageManager {
    if let Ok(raw) = std::fs::read(repository.join("package.json")) {
        if let Ok(package) = serde_json::from_slice::<Value>(&raw) {
            if let Some(manager) = package
                .get("packageManager")
                .and_then(Value::as_str)
                .and_then(|value| value.split('@').next())
            {
                match manager {
                    "pnpm" => return PackageManager::Pnpm,
                    "yarn" => return PackageManager::Yarn,
                    "bun" => return PackageManager::Bun,
                    "npm" => return PackageManager::Npm,
                    _ => {}
                }
            }
        }
    }
    if repository.join("pnpm-lock.yaml").is_file() {
        PackageManager::Pnpm
    } else if repository.join("bun.lock").is_file() || repository.join("bun.lockb").is_file() {
        PackageManager::Bun
    } else if repository.join("yarn.lock").is_file() {
        PackageManager::Yarn
    } else {
        PackageManager::Npm
    }
}

/// The shelf name inside a `/_shelf/<name>` thumbnail. Every segment is a
/// plain name: none is empty, `.`, or `..`.
pub(crate) fn shelf_thumbnail_name(value: &str) -> Option<&str> {
    let name = value.strip_prefix("/_shelf/")?;
    let named = !name.is_empty()
        && !name.contains('\\')
        && !name.contains('\0')
        && name
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    named.then_some(name)
}

/// Next.js builds may fetch Google Fonts via `next/font/google`; all other
/// framework builds and function bundles run with network isolation.
fn build_network_for_framework(framework: Framework) -> BuildNetwork {
    if framework == Framework::Next {
        BuildNetwork::Shared
    } else {
        BuildNetwork::Isolated
    }
}

pub(crate) fn sandboxed_build(
    program: &str,
    args: &[String],
    repository: &Path,
    sandbox_build: bool,
    network: BuildNetwork,
) -> Result<Command> {
    if sandbox_build && !userns_bwrap_ready() {
        bail!("Eve builds need the setuid helper {USERNS_BWRAP}");
    }
    let mut cmd = if sandbox_build {
        helper_build_command(program, args, repository, network)
    } else {
        let mut cmd = Command::new(program);
        cmd.args(args);
        cmd
    };
    cmd.current_dir(repository);
    crate::credentials::strip_credentials(&mut cmd);
    Ok(cmd)
}

fn userns_bwrap_ready() -> bool {
    #[cfg(all(unix, test))]
    if let Some(path) = USERNS_BWRAP_PATH.with(|slot| slot.borrow().clone()) {
        return userns_helper_is_setuid(&path);
    }
    #[cfg(unix)]
    {
        userns_helper_is_setuid(Path::new(USERNS_BWRAP))
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[cfg(unix)]
fn userns_helper_is_setuid(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    meta.is_file() && meta.permissions().mode() & 0o4000 != 0
}

#[cfg(test)]
fn set_userns_bwrap_path(path: Option<PathBuf>) {
    USERNS_BWRAP_PATH.with(|slot| *slot.borrow_mut() = path);
}

fn helper_build_command(
    program: &str,
    args: &[String],
    repository: &Path,
    network: BuildNetwork,
) -> Command {
    let mut cmd = Command::new(USERNS_BWRAP);
    cmd.args(helper_build_args(program, args, repository, network));
    cmd
}

fn normalize_deny_path(path: &Path) -> Option<String> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    let text = normalized.to_str()?;
    if text.starts_with('/') && text != "/" {
        Some(text.to_string())
    } else {
        None
    }
}

fn dynamic_deny_paths(repository: &Path) -> Vec<String> {
    let mut candidates = crate::credentials::config_deny_dirs();
    let repo_abs = if repository.is_absolute() {
        Some(repository.to_path_buf())
    } else {
        std::env::current_dir().ok().map(|cwd| cwd.join(repository))
    };
    if let Some(mcp_dir) = repo_abs
        .as_deref()
        .and_then(Path::parent)
        .map(|parent| parent.join(".maypop-mcp"))
        .filter(|path| path.symlink_metadata().is_ok())
    {
        candidates.push(mcp_dir);
    }
    let mut denies = Vec::new();
    for candidate in candidates {
        if let Some(normalized) = normalize_deny_path(&candidate) {
            if !denies.contains(&normalized) {
                denies.push(normalized);
            }
        }
    }
    denies
}

fn helper_build_args(
    program: &str,
    args: &[String],
    repository: &Path,
    network: BuildNetwork,
) -> Vec<String> {
    let mut out = vec!["--cwd".into(), repository.display().to_string()];
    if network == BuildNetwork::Isolated {
        out.push("--unshare-net".into());
    }
    for deny in dynamic_deny_paths(repository) {
        out.push("--deny".into());
        out.push(deny);
    }
    out.extend([
        "--setenv".into(),
        "PATH".into(),
        "/usr/local/bin:/usr/bin:/bin".into(),
        "--setenv".into(),
        "HOME".into(),
        "/tmp/home".into(),
        "--setenv".into(),
        "MAYPOP_AGENT_SANDBOX_INNER".into(),
        "1".into(),
        "--".into(),
        program.into(),
    ]);
    out.extend(args.iter().cloned());
    out
}

fn require_safe_relative_path(path: &Path, field: &str) -> Result<()> {
    if path.as_os_str().is_empty() || path.is_absolute() {
        bail!("{field} must be a relative path");
    }
    if path.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        bail!("{field} must stay inside the Git repository");
    }
    Ok(())
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

mod config;
use config::*;
pub(crate) use config::{app_config, create_config, existing_app_config, ignore_maypop_local};

#[cfg(test)]
mod tests;
