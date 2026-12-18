use std::{
    fs::{self, FileTimes},
    path::{Path, PathBuf},
    process::{Command, Output},
};

use anyhow::{Context, Result, bail};

use super::git::{SAFE_GIT_CONFIG_ARGS, shell_quote};

/// Temporary isolated `GIT_DIR` that never loads the checkout's `.git/config`,
/// `.git/hooks`, or `.git/info/attributes`.
pub(super) struct IsolatedGitDir {
    dir: PathBuf,
    work_tree: PathBuf,
    index: Option<PathBuf>,
}

pub(super) struct IsolatedPushRemote<'a> {
    pub(super) name: &'a str,
    pub(super) push_urls: &'a [String],
    pub(super) api_origin: &'a str,
}

impl IsolatedGitDir {
    pub(super) fn open(
        repository: &Path,
        push_remote: Option<&IsolatedPushRemote<'_>>,
    ) -> Result<Self> {
        let work_tree =
            fs::canonicalize(repository).context("could not resolve the Git repository root")?;
        let real_git_dir = resolve_checkout_git_dir(&work_tree)?;
        let storage_dir = resolve_storage_dir(&real_git_dir);

        let dir = std::env::temp_dir().join(format!("maypop-cli-git-iso-{}", uuid::Uuid::new_v4()));
        create_private_dir(&dir)?;
        let result = Self::populate(&dir, &work_tree, &real_git_dir, &storage_dir, push_remote);
        if result.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        result
    }

    fn populate(
        dir: &Path,
        work_tree: &Path,
        real_git_dir: &Path,
        storage_dir: &Path,
        push_remote: Option<&IsolatedPushRemote<'_>>,
    ) -> Result<Self> {
        let hooks_dir = dir.join("hooks");
        create_private_dir(&hooks_dir)?;
        let info_dir = dir.join("info");
        create_private_dir(&info_dir)?;

        write_private_file(&info_dir.join("attributes"), "* -filter\n")?;
        copy_regular_exclude(real_git_dir, storage_dir, &info_dir.join("exclude"))?;

        let head_src = real_git_dir.join("HEAD");
        if is_regular_file(&head_src) {
            fs::copy(&head_src, dir.join("HEAD")).context("could not copy Git HEAD")?;
        }

        for entry in ["objects", "refs", "packed-refs", "shallow"] {
            let src = storage_dir.join(entry);
            if src.exists() {
                link_or_copy(&src, &dir.join(entry))?;
            }
        }

        let index = copy_index_preserving_mtime(real_git_dir, dir)?;
        let config = build_isolated_config(&hooks_dir, push_remote)?;
        write_private_file(&dir.join("config"), &config)?;

        Ok(Self {
            dir: dir.to_path_buf(),
            work_tree: work_tree.to_path_buf(),
            index,
        })
    }

    pub(super) fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(&self.work_tree)
            .args(SAFE_GIT_CONFIG_ARGS)
            .args([
                "-c",
                "core.attributesFile=/dev/null",
                "-c",
                "http.proxy=",
                "-c",
                "http.sslVerify=true",
            ])
            .args(args)
            .env("GIT_DIR", &self.dir)
            .env("GIT_WORK_TREE", &self.work_tree)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_COUNT", "0")
            .env_remove("GIT_ASKPASS")
            .env_remove("GIT_EXTERNAL_DIFF")
            .env_remove("GIT_SSH")
            .env_remove("GIT_SSH_COMMAND")
            .env_remove("GIT_PROXY_COMMAND")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env_remove("GIT_COMMON_DIR")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES");
        if let Some(index) = &self.index {
            command.env("GIT_INDEX_FILE", index);
        } else {
            command.env_remove("GIT_INDEX_FILE");
        }
        command
    }

    pub(super) fn output(&self, args: &[&str]) -> Result<Output> {
        let mut command = self.command(args);
        command.env_remove("MAYPOP_TOKEN");
        command
            .output()
            .with_context(|| format!("could not run git {}", args.join(" ")))
    }
}

impl Drop for IsolatedGitDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn build_isolated_config(
    hooks_dir: &Path,
    push_remote: Option<&IsolatedPushRemote<'_>>,
) -> Result<String> {
    let hooks = escape_git_config_value(&hooks_dir.to_string_lossy())?;
    let mut config = format!(
        "[core]\n\
         \trepositoryformatversion = 0\n\
         \tbare = false\n\
         \thooksPath = {hooks}\n\
         \tfsmonitor =\n\
         \tuseBuiltinFSMonitor = false\n\
         \tattributesFile = /dev/null\n\
         [http]\n\
         \tproxy =\n\
         \tsslVerify = true\n\
         [filter \"lfs\"]\n\
         \tsmudge =\n\
         \tclean =\n\
         \tprocess =\n\
         \trequired = false\n\
         [protocol \"ssh\"]\n\
         \tallow = never\n\
         [protocol \"git\"]\n\
         \tallow = never\n\
         [protocol \"ext\"]\n\
         \tallow = never\n\
         [submodule]\n\
         \trecurse = false\n\
         [fetch]\n\
         \trecurseSubmodules = false\n\
         [push]\n\
         \trecurseSubmodules = no\n"
    );
    if let Some(remote) = push_remote {
        let name = escape_git_config_section(remote.name)?;
        if remote.push_urls.is_empty() {
            bail!("remote {} has no push URL", remote.name);
        }
        config.push_str(&format!("[remote \"{name}\"]\n"));
        for url in remote.push_urls {
            let escaped = escape_git_config_value(url)?;
            config.push_str(&format!("\turl = {escaped}\n"));
        }
        let origin = escape_git_config_section(remote.api_origin)?;
        let helper = format!(
            "!maypop --url={} git-credential",
            shell_quote(remote.api_origin)
        );
        let escaped_helper = escape_git_config_value(&helper)?;
        config.push_str(&format!(
            "[credential]\n\
             \thelper =\n\
             \tuseHttpPath = true\n\
             [credential \"{origin}\"]\n\
             \thelper =\n\
             \thelper = {escaped_helper}\n"
        ));
    }
    Ok(config)
}

fn escape_git_config_section(value: &str) -> Result<String> {
    if value.contains('\r') || value.contains('\n') || value.contains('\0') {
        bail!("invalid Git configuration section value");
    }
    Ok(value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn escape_git_config_value(value: &str) -> Result<String> {
    if value.contains('\r') || value.contains('\n') || value.contains('\0') {
        bail!("invalid Git configuration value");
    }
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("\"{escaped}\""))
}

fn resolve_checkout_git_dir(work_tree: &Path) -> Result<PathBuf> {
    let dot_git = work_tree.join(".git");
    let meta = fs::symlink_metadata(&dot_git)
        .with_context(|| format!("{} is not a Git repository", work_tree.display()))?;
    if meta.is_dir() {
        return fs::canonicalize(&dot_git).context("could not resolve .git directory");
    }
    if meta.is_file() {
        let content = fs::read_to_string(&dot_git).context("could not read .git pointer file")?;
        for line in content.lines() {
            if let Some(target) = line.strip_prefix("gitdir:") {
                let target = target.trim();
                let resolved = if Path::new(target).is_absolute() {
                    PathBuf::from(target)
                } else {
                    work_tree.join(target)
                };
                return fs::canonicalize(resolved).context("could not resolve gitdir target");
            }
        }
    }
    bail!("{} is not a Git repository", work_tree.display())
}

fn resolve_storage_dir(real_git_dir: &Path) -> PathBuf {
    if real_git_dir.join("objects").exists() {
        return real_git_dir.to_path_buf();
    }
    let common_ref = real_git_dir.join("commondir");
    if is_regular_file(&common_ref) {
        if let Ok(raw) = fs::read_to_string(&common_ref) {
            let rel = raw.trim();
            if !rel.is_empty() {
                let candidate = real_git_dir.join(rel);
                if let Ok(canonical) = fs::canonicalize(candidate) {
                    if canonical.is_dir() {
                        return canonical;
                    }
                }
            }
        }
    }
    real_git_dir.to_path_buf()
}

fn copy_regular_exclude(real_git_dir: &Path, storage_dir: &Path, dest: &Path) -> Result<()> {
    let direct = real_git_dir.join("info").join("exclude");
    let common = storage_dir.join("info").join("exclude");
    let source = if is_regular_file(&direct) {
        Some(direct)
    } else if is_regular_file(&common) {
        Some(common)
    } else {
        None
    };
    if let Some(src) = source {
        fs::copy(src, dest).context("could not copy Git info/exclude")?;
    }
    Ok(())
}

fn copy_index_preserving_mtime(
    real_git_dir: &Path,
    isolated_dir: &Path,
) -> Result<Option<PathBuf>> {
    let src = real_git_dir.join("index");
    if !is_regular_file(&src) {
        return Ok(None);
    }
    let meta = fs::metadata(&src).context("could not stat Git index")?;
    let dest = isolated_dir.join("index");
    fs::copy(&src, &dest).context("could not copy Git index")?;
    if let Ok(modified) = meta.modified() {
        let mut times = FileTimes::new().set_modified(modified);
        if let Ok(accessed) = meta.accessed() {
            times = times.set_accessed(accessed);
        }
        if let Ok(file) = fs::OpenOptions::new().write(true).open(&dest) {
            let _ = file.set_times(times);
        }
    }
    Ok(Some(dest))
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file())
}

fn create_private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).with_context(|| format!("could not create {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .with_context(|| format!("could not chmod {}", path.display()))?;
    }
    Ok(())
}

fn write_private_file(path: &Path, contents: &str) -> Result<()> {
    fs::write(path, contents).with_context(|| format!("could not write {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("could not chmod {}", path.display()))?;
    }
    Ok(())
}

#[cfg(unix)]
fn link_or_copy(src: &Path, dest: &Path) -> Result<()> {
    std::os::unix::fs::symlink(src, dest)
        .with_context(|| format!("could not symlink {} -> {}", dest.display(), src.display()))
}

#[cfg(not(unix))]
fn link_or_copy(src: &Path, dest: &Path) -> Result<()> {
    if src.is_dir() {
        copy_dir_recursive(src, dest)
    } else {
        fs::copy(src, dest)
            .map(drop)
            .with_context(|| format!("could not copy {} -> {}", src.display(), dest.display()))
    }
}

#[cfg(not(unix))]
fn copy_dir_recursive(src: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
