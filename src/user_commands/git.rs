use std::time::Duration;

use super::*;

const PUSH_RETRY_DELAYS: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
];

pub(super) fn prepare_repository(path: &Path) -> Result<PathBuf> {
    Command::new("git")
        .arg("--version")
        .output()
        .context("Git is required but was not found in PATH")?;
    std::fs::create_dir_all(path)
        .with_context(|| format!("could not create {}", path.display()))?;
    if repository_root(path.to_path_buf()).is_err() {
        let initialized = Command::new("git")
            .args(["init", "-b", "main"])
            .arg(path)
            .output()
            .context("could not start git init")?;
        if !initialized.status.success() {
            bail!("git init failed: {}", stderr(&initialized));
        }
    }
    let root = repository_root(path.to_path_buf())?;
    let expected = std::fs::canonicalize(path)?;
    if root != expected {
        bail!("{} is inside another Git repository", path.display());
    }
    Ok(root)
}

pub(super) fn repository_root(path: PathBuf) -> Result<PathBuf> {
    let root = successful_git(&path, &["rev-parse", "--show-toplevel"])?;
    std::fs::canonicalize(root).context("could not resolve the Git repository root")
}

pub(super) fn configure_repository(
    repository: &Path,
    api_url: &str,
    app_id: &str,
    remote: &str,
) -> Result<()> {
    run_git(repository, &["remote", "add", MAYPOP_REMOTE, remote])?;
    run_git(repository, &["config", "--local", APP_ID_KEY, app_id])?;
    run_git(
        repository,
        &["config", "--local", API_URL_KEY, &api_origin(api_url)?],
    )?;
    configure_credential_helper(repository, api_url, remote)?;
    Ok(())
}

pub(super) const SAFE_GIT_CONFIG_ARGS: &[&str] = &[
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=",
    "-c",
    "core.useBuiltinFSMonitor=false",
    "-c",
    "fetch.recurseSubmodules=false",
    "-c",
    "submodule.recurse=false",
    "-c",
    "push.recurseSubmodules=no",
    "-c",
    "protocol.ext.allow=never",
];

fn credential_helper_command(api_url: &str) -> Result<String> {
    Ok(format!(
        "!maypop --url={} git-credential",
        shell_quote(&api_origin(api_url)?)
    ))
}

fn configure_credential_helper(repository: &Path, api_url: &str, remote: &str) -> Result<()> {
    let helper_scope = credential_scope(remote)?;
    let helper_key = format!("credential.{helper_scope}.helper");
    let _ = git_output(
        repository,
        &["config", "--local", "--unset-all", &helper_key],
    )?;
    run_git(repository, &["config", "--local", "--add", &helper_key, ""])?;
    let helper = credential_helper_command(api_url)?;
    run_git(
        repository,
        &["config", "--local", "--add", &helper_key, &helper],
    )?;
    run_git(
        repository,
        &["config", "--local", "credential.useHttpPath", "true"],
    )?;
    Ok(())
}

/// `git push <remote> HEAD:refs/heads/main` with no extra flags.
pub(super) fn git_head_push_args(remote: &str) -> Vec<String> {
    vec![
        "push".to_string(),
        remote.to_string(),
        "HEAD:refs/heads/main".to_string(),
    ]
}

pub(super) fn push_head_to_app(
    repository: &Path,
    remote: &str,
    api_url: &str,
    token: &str,
) -> Result<()> {
    push_head_to_app_with_retries(repository, remote, api_url, token, &PUSH_RETRY_DELAYS)
}

pub(super) fn push_head_to_app_with_retries(
    repository: &Path,
    remote: &str,
    api_url: &str,
    token: &str,
    retry_delays: &[Duration],
) -> Result<()> {
    let args = git_head_push_args(remote);
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let mut retry_delays = retry_delays.iter();
    loop {
        let output = git_output_with_auth(repository, remote, &args, api_url, token)?;
        if output.status.success() {
            return Ok(());
        }
        let message = stderr(&output);
        let retry_delay = retry_delays
            .next()
            .filter(|_| is_transient_push_failure(&message));
        let Some(delay) = retry_delay else {
            bail!("git {} failed: {message}", args.join(" "));
        };
        eprintln!(
            "Maypop's Git server is briefly unavailable; pushing again in {}s.",
            delay.as_secs()
        );
        std::thread::sleep(*delay);
    }
}

fn is_transient_push_failure(stderr: &str) -> bool {
    const TRANSIENT: &[&str] = &[
        "http 502",
        "http 503",
        "http 504",
        "returned error: 502",
        "returned error: 503",
        "returned error: 504",
        "could not resolve",
        "failed to connect",
        "connection reset",
        "empty reply",
    ];
    let from_git = stderr
        .lines()
        .filter(|line| !line.starts_with("remote:"))
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    !from_git.contains("rejected]") && TRANSIENT.iter().any(|sign| from_git.contains(sign))
}

/// The name of the remote that points at this app, whatever it is called.
pub(super) fn find_app_remote(
    repository: &Path,
    api_url: &str,
    expected_remote: &str,
    legacy_remote: &str,
    app_id: &str,
) -> Result<String> {
    let remotes: Vec<String> = successful_git(repository, &["remote"])?
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    for remote in &remotes {
        repair_legacy_remote(
            repository,
            remote,
            api_url,
            legacy_remote,
            expected_remote,
            app_id,
        )?;
    }
    let app_remote = app_repo_remote(api_url, app_id)?;
    for remote in &remotes {
        let fetch_urls = configured_remote_urls(repository, remote)?;
        let push_urls = configured_push_urls(repository, remote, &fetch_urls)?;
        if !remote_is_configured_for_app(&fetch_urls, &push_urls, api_url, app_id) {
            continue;
        }
        let pushed = git_push_urls(repository, remote)?;
        if pushed.len() == 1 && urls_equal(&pushed[0], &app_remote) {
            return Ok(remote.clone());
        }
    }
    bail!(
        "no Git remote points at this Maypop app; add one with `git remote add {MAYPOP_REMOTE} {app_remote}`"
    );
}

fn configured_remote_urls(repository: &Path, remote: &str) -> Result<Vec<String>> {
    let urls = git_config_values(repository, &format!("remote.{remote}.url"))?;
    if urls.is_empty() {
        bail!("remote {remote} has no URL");
    }
    Ok(urls)
}

fn configured_push_urls(
    repository: &Path,
    remote: &str,
    fetch_urls: &[String],
) -> Result<Vec<String>> {
    let pushurls = git_config_values(repository, &format!("remote.{remote}.pushurl"))?;
    if pushurls.is_empty() {
        Ok(fetch_urls.to_vec())
    } else {
        Ok(pushurls)
    }
}

pub(super) fn remote_is_configured_for_app(
    fetch_urls: &[String],
    push_urls: &[String],
    api_url: &str,
    app_id: &str,
) -> bool {
    let Ok(app_remote) = app_repo_remote(api_url, app_id) else {
        return false;
    };
    let Some(app_remote) = canonical_git_url(&app_remote) else {
        return false;
    };
    let expected_path = format!("/git/apps/{app_id}");
    let fetches_ok = !fetch_urls.is_empty()
        && fetch_urls.iter().all(|fetch_url| {
            let Some(fetch) = canonical_git_url(fetch_url) else {
                return false;
            };
            fetch == app_remote
                || git_url_path(fetch_url).as_deref() == Some(expected_path.as_str())
        });
    fetches_ok
        && !push_urls.is_empty()
        && push_urls
            .iter()
            .all(|push| canonical_git_url(push).as_deref() == Some(app_remote.as_str()))
}

fn canonical_git_url(url: &str) -> Option<String> {
    let mut parsed = Url::parse(url).ok()?;
    if parsed.query().is_some() || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    parsed.set_fragment(None);
    let path = parsed.path().trim_end_matches('/').to_string();
    parsed.set_path(&path);
    Some(trim_url(parsed.as_str()).to_string())
}

fn git_url_path(url: &str) -> Option<String> {
    canonical_git_url(url).and_then(|canonical| {
        Url::parse(&canonical)
            .ok()
            .map(|parsed| parsed.path().to_string())
    })
}

fn urls_equal(left: &str, right: &str) -> bool {
    canonical_git_url(left).is_some() && canonical_git_url(left) == canonical_git_url(right)
}

pub(super) fn app_repo_remote(api_url: &str, app_id: &str) -> Result<String> {
    Ok(format!("{}/git/apps/{app_id}", api_origin(api_url)?))
}

fn repair_legacy_remote(
    repository: &Path,
    remote: &str,
    api_url: &str,
    legacy_remote: &str,
    expected_remote: &str,
    app_id: &str,
) -> Result<bool> {
    let app_remote = app_repo_remote(api_url, app_id)?;
    let fetch_urls = configured_remote_urls(repository, remote)?;
    if fetch_urls.len() != 1 {
        return Ok(false);
    }
    let fetch = fetch_urls[0].clone();
    let retired = urls_equal(&fetch, legacy_remote) || urls_equal(&fetch, expected_remote);
    if !retired || urls_equal(&fetch, &app_remote) {
        return Ok(false);
    }
    let pushurl_key = format!("remote.{remote}.pushurl");
    let previous_pushurls = git_config_values(repository, &pushurl_key)?;
    let push_urls = if previous_pushurls.is_empty() {
        vec![fetch.clone()]
    } else {
        previous_pushurls.clone()
    };
    if push_urls.is_empty() || !push_urls.iter().all(|push| urls_equal(push, &fetch)) {
        return Ok(false);
    }
    let restore = || -> Result<()> {
        run_git(repository, &["remote", "set-url", remote, &fetch])?;
        unset_git_config_all(repository, &pushurl_key)?;
        for push in &previous_pushurls {
            run_git(
                repository,
                &["remote", "set-url", "--add", "--push", remote, push],
            )?;
        }
        Ok(())
    };
    configure_credential_helper(repository, api_url, &app_remote)?;
    if let Err(error) = run_git(repository, &["remote", "set-url", remote, &app_remote]) {
        restore()?;
        return Err(error);
    }
    if let Err(error) = unset_git_config_all(repository, &pushurl_key) {
        restore()?;
        return Err(error);
    }
    let pushed = git_push_urls(repository, remote)?;
    if pushed.len() != 1 || !urls_equal(&pushed[0], &app_remote) {
        restore()?;
        bail!("could not move remote {remote} onto the Maypop app repository");
    }
    if let (Ok(old_scope), Ok(new_scope)) =
        (credential_scope(&fetch), credential_scope(&app_remote))
    {
        if old_scope != new_scope {
            unset_git_config_all(repository, &format!("credential.{old_scope}.helper"))?;
        }
    }
    println!("Moved the Git remote to {app_remote}.");
    Ok(true)
}

pub(super) fn git_push_urls(repository: &Path, remote: &str) -> Result<Vec<String>> {
    Ok(successful_git(
        repository,
        &["remote", "get-url", "--all", "--push", remote],
    )?
    .lines()
    .map(str::trim)
    .filter(|line| !line.is_empty())
    .map(str::to_string)
    .collect())
}

pub(super) fn git_remote_url(git_server_url: &str, git_user_id: &str, app_id: &str) -> Result<Url> {
    let mut url = Url::parse(trim_url(git_server_url)).context("invalid Maypop Git server URL")?;
    let base_path = url.path().trim_end_matches('/');
    url.set_path(&format!("{base_path}/{git_user_id}/{app_id}"));
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

pub(super) fn git_server_url(user: &CredentialUser, api_url: &str) -> String {
    if user.git_server_url.is_empty() {
        format!("{}/git", trim_url(api_url))
    } else {
        trim_url(&user.git_server_url).to_string()
    }
}

fn credential_scope(remote: &str) -> Result<String> {
    let url = Url::parse(remote).context("invalid Maypop Git remote URL")?;
    Ok(url.origin().ascii_serialization())
}

pub(super) fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

pub(super) fn git_config(repository: &Path, key: &str) -> Result<Option<String>> {
    Ok(git_config_values(repository, key)?.into_iter().next())
}

pub(super) fn git_config_values(repository: &Path, key: &str) -> Result<Vec<String>> {
    let output = git_output(repository, &["config", "--local", "--get-all", key])?;
    match output.status.code() {
        Some(0) => Ok(String::from_utf8(output.stdout)?
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()),
        Some(1) | Some(5) => Ok(Vec::new()),
        _ => bail!("git config --get-all {key} failed: {}", stderr(&output)),
    }
}

fn unset_git_config_all(repository: &Path, key: &str) -> Result<()> {
    let output = git_output(repository, &["config", "--local", "--unset-all", key])?;
    match output.status.code() {
        Some(0) | Some(5) => Ok(()),
        _ => bail!("git config --unset-all {key} failed: {}", stderr(&output)),
    }
}

pub(super) fn run_git(repository: &Path, args: &[&str]) -> Result<()> {
    let output = git_output(repository, args)?;
    if !output.status.success() {
        bail!("git {} failed: {}", args.join(" "), stderr(&output));
    }
    Ok(())
}

fn git_output_with_auth(
    repository: &Path,
    remote: &str,
    args: &[&str],
    api_url: &str,
    token: &str,
) -> Result<Output> {
    #[cfg(test)]
    LAST_GIT_ARGS.with(|cell| {
        *cell.borrow_mut() = args.iter().map(|arg| (*arg).to_string()).collect();
    });
    let origin = api_origin(api_url)?;
    let push_urls = git_push_urls(repository, remote)?;
    let isolated = git_isolated::IsolatedGitDir::open(
        repository,
        Some(&git_isolated::IsolatedPushRemote {
            name: remote,
            push_urls: &push_urls,
            api_origin: &origin,
        }),
    )?;
    let mut command = isolated.command(args);
    command
        .env("LC_ALL", "C")
        .env("MAYPOP_URL", &origin)
        .env("MAYPOP_TOKEN", token)
        .output()
        .with_context(|| format!("could not run git {}", args.join(" ")))
}

pub(super) fn isolated_git_output(repository: &Path, args: &[&str]) -> Result<Output> {
    let isolated = git_isolated::IsolatedGitDir::open(repository, None)?;
    isolated.output(args)
}

pub(super) fn successful_isolated_git(repository: &Path, args: &[&str]) -> Result<String> {
    let output = isolated_git_output(repository, args)?;
    if !output.status.success() {
        bail!("git {} failed: {}", args.join(" "), stderr(&output));
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_string())
}

pub(super) fn successful_git(repository: &Path, args: &[&str]) -> Result<String> {
    let output = git_output(repository, args)?;
    if !output.status.success() {
        bail!("git {} failed: {}", args.join(" "), stderr(&output));
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_string())
}

pub(super) fn git_output(repository: &Path, args: &[&str]) -> Result<Output> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repository)
        .args(SAFE_GIT_CONFIG_ARGS)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("MAYPOP_TOKEN")
        .env_remove("GIT_ASKPASS")
        .env_remove("GIT_EXTERNAL_DIFF")
        .env_remove("GIT_SSH")
        .env_remove("GIT_SSH_COMMAND")
        .env_remove("GIT_PROXY_COMMAND")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT");
    #[cfg(test)]
    TEST_GIT_CONFIG_GLOBAL.with(|path| {
        if let Some(config) = path.borrow().as_ref() {
            command.env("GIT_CONFIG_GLOBAL", config);
            command.env("GIT_CONFIG_NOSYSTEM", "1");
        }
    });
    command
        .output()
        .with_context(|| format!("could not run git {}", args.join(" ")))
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_string()
}
