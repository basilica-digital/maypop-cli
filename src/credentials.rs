//! Local persistence for named Maypop CLI profiles.

use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use url::Url;

pub(crate) const DEFAULT_API_URL: &str = "https://api.app.maypop.ai";
const FALLBACK_PROFILE: &str = "default";

/// A token override with the API URL explicitly chosen on the command line.
#[derive(Clone, Copy)]
pub(crate) struct TokenOverride<'a> {
    pub(crate) token: &'a str,
    pub(crate) explicit_url: Option<&'a str>,
}

impl TokenOverride<'_> {
    /// Return the token only for an explicitly selected or recognized API origin.
    pub(crate) fn for_api(&self, api_url: &str) -> Result<&str> {
        if api_urls_match(api_url, DEFAULT_API_URL)
            || self
                .explicit_url
                .is_some_and(|url| api_urls_match(api_url, url))
            || !all_for(api_url)?.is_empty()
        {
            return Ok(self.token);
        }
        bail!(
            "refusing to send a token override to an unrecognized API host; sign in with `maypop --url <url> auth` or explicitly pass --api-url <url> with the token"
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Credentials {
    pub api_url: String,
    pub token: String,
    pub expires_at: String,
    pub user: CredentialUser,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CredentialUser {
    pub id: String,
    pub username: String,
    pub name: Option<String>,
    pub email: String,
    #[serde(default)]
    pub git_user_id: String,
    #[serde(default)]
    pub git_server_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CredentialStore {
    version: u8,
    default_profile: String,
    profiles: BTreeMap<String, Credentials>,
}

#[derive(Debug)]
pub(crate) struct SavedProfile {
    pub name: String,
    pub credentials: Credentials,
    pub is_default: bool,
}

fn non_empty_env(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

pub(crate) fn functions_toolchain() -> Option<PathBuf> {
    non_empty_env("MAYPOP_FUNCTIONS_TOOLCHAIN_DIR").map(PathBuf::from)
}

pub(crate) fn is_sandbox_inner() -> bool {
    non_empty_env("MAYPOP_AGENT_SANDBOX_INNER").is_some_and(|value| value == "1")
}

pub(crate) fn config_deny_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(config_dir) = non_empty_env("MAYPOP_CONFIG_DIR") {
        dirs.push(PathBuf::from(config_dir));
    }
    if let Some(xdg) = non_empty_env("XDG_CONFIG_HOME") {
        dirs.push(PathBuf::from(xdg).join("maypop"));
    }
    dirs
}

pub(crate) fn strip_credentials(cmd: &mut std::process::Command) {
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("MAYPOP_EVE_") {
            cmd.env_remove(key);
        }
    }
    cmd.env_remove("MAYPOP_TOKEN")
        .env_remove("MAYPOP_TOKEN_FD")
        .env_remove("MAYPOP_BRIDGE_TOKEN");
}

pub(crate) fn path() -> Result<PathBuf> {
    let roots = [
        ("MAYPOP_CONFIG_DIR", ""),
        ("XDG_CONFIG_HOME", "maypop"),
        #[cfg(windows)]
        ("APPDATA", "maypop"),
    ];
    for (variable, subdirectory) in roots {
        if let Some(directory) = std::env::var_os(variable) {
            return Ok(PathBuf::from(directory)
                .join(subdirectory)
                .join("profiles.json"));
        }
    }
    let Some(home) = std::env::var_os("HOME") else {
        bail!("cannot find a config directory; set MAYPOP_CONFIG_DIR");
    };
    Ok(PathBuf::from(home)
        .join(".config")
        .join("maypop")
        .join("profiles.json"))
}

pub(crate) fn selected_profile(explicit: Option<&str>) -> Result<String> {
    if let Some(name) = explicit {
        validate_profile_name(name)?;
        return Ok(name.to_string());
    }
    Ok(load_store(&path()?)?
        .map(|store| store.default_profile)
        .unwrap_or_else(|| FALLBACK_PROFILE.into()))
}

pub(crate) fn api_url_for(profile: &str, explicit_url: Option<&str>) -> Result<String> {
    if let Some(url) = explicit_url {
        return api_origin(url);
    }
    if let Some(credentials) = profile_credentials(profile)? {
        return api_origin(&credentials.api_url);
    }
    if profile == FALLBACK_PROFILE {
        return Ok(DEFAULT_API_URL.into());
    }
    bail!(
        "profile `{profile}` does not exist; authenticate it with `maypop --profile {profile} --url <url> auth`"
    )
}

pub(crate) fn token_for(api_url: &str, profile: Option<&str>) -> Result<Option<String>> {
    Ok(load_for(api_url, profile)?.map(|credentials| credentials.token))
}

/// Read credentials for an API origin, preferring an explicitly named profile.
pub(crate) fn load_for(api_url: &str, profile: Option<&str>) -> Result<Option<Credentials>> {
    let Some(store) = load_store(&path()?)? else {
        return Ok(None);
    };
    select_credentials(&store, api_url, profile)
}

fn select_credentials(
    store: &CredentialStore,
    api_url: &str,
    profile: Option<&str>,
) -> Result<Option<Credentials>> {
    if let Some(name) = profile {
        validate_profile_name(name)?;
        let Some(credentials) = store.profiles.get(name).cloned() else {
            return Ok(None);
        };
        if !api_urls_match(&credentials.api_url, api_url) {
            bail!(
                "profile `{name}` uses {}, but this app uses {}",
                api_origin(&credentials.api_url).unwrap_or_else(|_| credentials.api_url.clone()),
                api_origin(api_url).unwrap_or_else(|_| api_url.to_string())
            );
        }
        return Ok(Some(credentials));
    }
    if let Some(credentials) = store.profiles.get(&store.default_profile) {
        if api_urls_match(&credentials.api_url, api_url) {
            return Ok(Some(credentials.clone()));
        }
    }
    Ok(newest_first(store, api_url).into_iter().next())
}

fn newest_first(store: &CredentialStore, api_url: &str) -> Vec<Credentials> {
    let mut matching: Vec<_> = store
        .profiles
        .values()
        .filter(|credentials| api_urls_match(&credentials.api_url, api_url))
        .cloned()
        .collect();
    matching.sort_by(|a, b| b.expires_at.cmp(&a.expires_at));
    matching
}

pub(crate) fn all_for(api_url: &str) -> Result<Vec<Credentials>> {
    Ok(load_store(&path()?)?
        .map(|store| newest_first(&store, api_url))
        .unwrap_or_default())
}

pub(crate) fn save(profile: &str, credentials: Credentials) -> Result<PathBuf> {
    validate_profile_name(profile)?;
    let path = path()?;
    save_profile_at(&path, profile, credentials)?;
    Ok(path)
}

pub(crate) fn profiles() -> Result<Vec<SavedProfile>> {
    let Some(store) = load_store(&path()?)? else {
        return Ok(Vec::new());
    };
    let default_profile = store.default_profile;
    Ok(store
        .profiles
        .into_iter()
        .map(|(name, credentials)| SavedProfile {
            is_default: name == default_profile,
            name,
            credentials,
        })
        .collect())
}

pub(crate) fn set_default(profile: &str) -> Result<PathBuf> {
    validate_profile_name(profile)?;
    let path = path()?;
    set_default_at(&path, profile)?;
    Ok(path)
}

fn profile_credentials(profile: &str) -> Result<Option<Credentials>> {
    validate_profile_name(profile)?;
    Ok(load_store(&path()?)?.and_then(|store| store.profiles.get(profile).cloned()))
}

fn validate_profile_name(name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        bail!("profile names may contain only letters, numbers, `-`, and `_`");
    }
    Ok(())
}

fn load_store(path: &Path) -> Result<Option<CredentialStore>> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("failed to read profiles from {}", path.display()));
        }
    };
    let store = serde_json::from_str::<CredentialStore>(&raw)
        .with_context(|| format!("invalid profiles file at {}", path.display()))?;
    if store.version != 1 {
        bail!(
            "profiles file at {} has unsupported version {}",
            path.display(),
            store.version
        );
    }
    if !store.profiles.contains_key(&store.default_profile) {
        bail!(
            "profiles file at {} selects missing default profile `{}`",
            path.display(),
            store.default_profile
        );
    }
    Ok(Some(store))
}

fn save_profile_at(path: &Path, profile: &str, credentials: Credentials) -> Result<()> {
    let mut store = load_store(path)?.unwrap_or_else(|| CredentialStore {
        version: 1,
        default_profile: profile.into(),
        profiles: BTreeMap::new(),
    });
    store.version = 1;
    store.profiles.insert(profile.into(), credentials);
    save_at(path, &store)
}

fn set_default_at(path: &Path, profile: &str) -> Result<()> {
    let mut store = load_store(path)?.context("no Maypop profiles are configured")?;
    if !store.profiles.contains_key(profile) {
        bail!("profile `{profile}` does not exist; run `maypop profile list`");
    }
    store.default_profile = profile.into();
    save_at(path, &store)
}

fn save_at(path: &Path, store: &CredentialStore) -> Result<()> {
    let directory = path
        .parent()
        .context("profiles path has no parent directory")?;
    fs::create_dir_all(directory)
        .with_context(|| format!("failed to create {}", directory.display()))?;

    let temporary = path.with_extension("json.tmp");
    let mut options = OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .with_context(|| format!("failed to create {}", temporary.display()))?;
    serde_json::to_writer_pretty(&mut file, store)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    fs::rename(&temporary, path)
        .with_context(|| format!("failed to replace {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub(crate) fn api_origin(api_url: &str) -> Result<String> {
    let parsed = Url::parse(api_url.trim_end_matches('/')).context("invalid Maypop API URL")?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("Maypop API URL must not include credentials");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        bail!("Maypop API URL must not include a query or fragment");
    }
    let path = parsed.path();
    if !path.is_empty() && path != "/" {
        bail!("Maypop API URL must not include a path");
    }
    Ok(parsed.origin().ascii_serialization())
}

pub(crate) fn api_urls_match(left: &str, right: &str) -> bool {
    matches!((api_origin(left), api_origin(right)), (Ok(a), Ok(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example_credentials(api_url: &str, username: &str) -> Credentials {
        Credentials {
            api_url: api_url.into(),
            token: format!("mpat_{username}"),
            expires_at: "2027-01-01T00:00:00Z".into(),
            user: CredentialUser {
                id: "00000000-0000-0000-0000-000000000001".into(),
                username: username.into(),
                name: Some("Gustavo".into()),
                email: "gustavo@example.com".into(),
                git_user_id: "user_gustavo".into(),
                git_server_url: format!("{api_url}/git"),
            },
        }
    }

    fn temporary_path() -> (PathBuf, PathBuf) {
        let directory = std::env::temp_dir().join(format!("maypop-cli-{}", uuid::Uuid::new_v4()));
        let path = directory.join("profiles.json");
        (directory, path)
    }

    #[test]
    fn profiles_roundtrip_and_the_default_can_change() {
        let (directory, path) = temporary_path();
        save_profile_at(
            &path,
            "local",
            example_credentials("http://localhost:3000", "local-user"),
        )
        .unwrap();
        save_profile_at(
            &path,
            "prod",
            example_credentials(DEFAULT_API_URL, "prod-user"),
        )
        .unwrap();
        set_default_at(&path, "prod").unwrap();

        let store = load_store(&path).unwrap().unwrap();
        assert_eq!(store.default_profile, "prod");
        assert_eq!(store.profiles.len(), 2);
        assert_eq!(store.profiles["local"].token, "mpat_local-user");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn profile_names_are_shell_and_config_safe() {
        for valid in ["local", "dev-2", "prod_eu"] {
            assert!(validate_profile_name(valid).is_ok());
        }
        for invalid in ["", "two words", "../prod", "dev.example"] {
            assert!(validate_profile_name(invalid).is_err());
        }
    }

    // INTENT(an_ended_login_does_not_hide_a_newer_one): The first profile name in the alphabet won,
    // so an ended `dev` login hid a valid `dev-basilica` login for the same server.
    #[test]
    fn an_ended_login_does_not_hide_a_newer_one() {
        let dev = "https://api.dev.maypop.ai";
        let mut ended = example_credentials(dev, "ended");
        ended.expires_at = "2026-12-20T17:05:22.969418897+00:00".into();
        let mut newer = example_credentials(dev, "newer");
        newer.expires_at = "2027-01-12T21:34:02.054847905+00:00".into();
        let store = CredentialStore {
            version: 1,
            default_profile: "prod".into(),
            profiles: BTreeMap::from([
                ("dev".into(), ended),
                ("dev-basilica".into(), newer),
                (
                    "prod".into(),
                    example_credentials(DEFAULT_API_URL, "prod-user"),
                ),
            ]),
        };
        let selected = select_credentials(&store, dev, None).unwrap().unwrap();
        assert_eq!(selected.user.username, "newer");
    }

    #[test]
    fn credential_selection_prefers_the_default_then_an_explicit_profile() {
        let store = CredentialStore {
            version: 1,
            default_profile: "prod".into(),
            profiles: BTreeMap::from([
                (
                    "dev".into(),
                    example_credentials("https://api.dev.maypop.ai", "dev-user"),
                ),
                (
                    "prod".into(),
                    example_credentials(DEFAULT_API_URL, "prod-user"),
                ),
            ]),
        };

        let production = select_credentials(&store, DEFAULT_API_URL, None)
            .unwrap()
            .unwrap();
        assert_eq!(production.user.username, "prod-user");
        let development = select_credentials(&store, "https://api.dev.maypop.ai/", Some("dev"))
            .unwrap()
            .unwrap();
        assert_eq!(development.user.username, "dev-user");
        assert!(select_credentials(&store, DEFAULT_API_URL, Some("dev")).is_err());
        let by_port = select_credentials(&store, "https://api.app.maypop.ai:443", None)
            .unwrap()
            .unwrap();
        assert_eq!(by_port.token, "mpat_prod-user");
        let by_case = select_credentials(&store, "https://API.app.maypop.ai", None)
            .unwrap()
            .unwrap();
        assert_eq!(by_case.token, "mpat_prod-user");
    }
}
