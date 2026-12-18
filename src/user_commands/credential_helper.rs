use super::*;

/// Implement Git's credential-helper protocol using the owner-only Maypop login.
pub(crate) fn git_credential(operation: &str, api_url: &str, profile: Option<&str>) -> Result<()> {
    if operation != "get" {
        return Ok(());
    }
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let Some((git_url, path)) = credential_request(&input) else {
        return Ok(());
    };
    // `api_url` is MAYPOP_URL when the environment token applies below, and
    // the saved login's origin otherwise; any other origin gets nothing.
    if !api_urls_match(&git_url, api_url) {
        return Ok(());
    }
    if let (Ok(token), Ok(configured_url)) =
        (std::env::var("MAYPOP_TOKEN"), std::env::var("MAYPOP_URL"))
    {
        if api_urls_match(&configured_url, api_url) && credential_path_matches_git(&path) {
            println!("username=maypop");
            println!("password={token}");
            return Ok(());
        }
    }
    let app_id = std::env::current_dir()
        .ok()
        .and_then(|dir| checkout_app_id(&dir));
    let saved = credential_login(api_url, profile, &path, app_id.as_deref())?;
    let Some(saved) = saved else {
        return Ok(());
    };
    println!("username=maypop");
    println!("password={}", saved.token);
    Ok(())
}

fn credential_path_matches_git(path: &str) -> bool {
    path.trim_start_matches('/').starts_with("git/")
}

fn credential_fields(input: &str) -> HashMap<&str, &str> {
    input
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect()
}

pub(super) fn credential_request(input: &str) -> Option<(String, String)> {
    let fields = credential_fields(input);
    let protocol = fields.get("protocol")?;
    let host = fields.get("host")?;
    let path = fields.get("path")?;
    Some((format!("{protocol}://{host}"), (*path).to_string()))
}

pub(super) fn checkout_app_id(start: &Path) -> Option<String> {
    repository_root(start.to_path_buf())
        .ok()
        .and_then(|root| git_config(&root, APP_ID_KEY).ok().flatten())
}

pub(super) fn credential_login(
    api_url: &str,
    profile: Option<&str>,
    path: &str,
    app_id: Option<&str>,
) -> Result<Option<credentials::Credentials>> {
    if profile.is_some() || app_repo_git_path(path, app_id) {
        Ok(credentials::load_for(api_url, profile)?
            .filter(|saved| credential_matches(&saved.user, path, app_id)))
    } else {
        Ok(credentials::all_for(api_url)?
            .into_iter()
            .find(|saved| credential_matches(&saved.user, path, app_id)))
    }
}

fn app_repo_git_path(path: &str, app_id: Option<&str>) -> bool {
    let Some(app_id) = app_id.filter(|id| !id.is_empty()) else {
        return false;
    };
    path.trim_start_matches('/') == format!("git/apps/{app_id}")
}

pub(super) fn credential_matches(user: &CredentialUser, path: &str, app_id: Option<&str>) -> bool {
    let path = path.trim_start_matches('/');
    if !user.git_user_id.is_empty() {
        let expected_prefix = format!("git/{}/", user.git_user_id);
        if path.starts_with(&expected_prefix) {
            return true;
        }
    }
    app_repo_git_path(path, app_id)
}
