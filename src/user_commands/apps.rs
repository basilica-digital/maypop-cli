use super::*;

pub(super) fn resolve_initial_app(
    repository: &Path,
    configured: Option<project::AppConfig>,
    name: Option<&str>,
    description: Option<&str>,
    visibility: Option<&str>,
) -> Result<project::AppConfig> {
    let mut app = configured.unwrap_or_default();
    app.name = name
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or(app.name)
        .or_else(|| {
            repository
                .file_name()
                .and_then(|value| value.to_str())
                .map(str::to_string)
        });
    app.description = description.map(str::to_string).or(app.description);
    app.visibility = Some(
        visibility
            .map(str::to_string)
            .or(app.visibility)
            .unwrap_or_else(|| "private".into()),
    );
    app.link_access.get_or_insert_with(|| {
        if app.visibility.as_deref() == Some("public") {
            "use".into()
        } else {
            "request".into()
        }
    });
    app.allow_remixing.get_or_insert(true);
    app.content_rating.get_or_insert_default();
    app.tags.get_or_insert_with(Vec::new);
    if app.name.is_none() {
        bail!("could not infer an app name; pass --name or set app.name in maypop.toml");
    }
    Ok(app)
}

/// Create an app identity and connect the selected directory to Maypop Git.
pub(crate) async fn init(
    api_url: &str,
    explicit_token: Option<TokenOverride<'_>>,
    profile: Option<&str>,
    path: &Path,
    name: Option<&str>,
    description: Option<&str>,
    visibility: Option<&str>,
) -> Result<()> {
    let repository = prepare_repository(path)?;
    if git_config(&repository, APP_ID_KEY)?.is_some() {
        bail!("this repository is already connected to a Maypop app");
    }
    if git_output(&repository, &["remote", "get-url", MAYPOP_REMOTE])?
        .status
        .success()
    {
        bail!("this repository already has a {MAYPOP_REMOTE} remote");
    }
    let token = required_token(api_url, profile, explicit_token)?;
    let http = client(Some(&token))?;
    let user = current_user(&http, api_url).await?;
    if user.git_user_id.is_empty() {
        bail!("your saved login predates Git access; run `maypop auth` again");
    }
    let app_id = uuid::Uuid::new_v4().to_string();
    let initial_app = resolve_initial_app(
        &repository,
        project::existing_app_config(&repository)?,
        name,
        description,
        visibility,
    )?;
    let app_name = initial_app
        .name
        .clone()
        .context("initial app name is missing")?;
    let app_visibility = initial_app
        .visibility
        .clone()
        .context("initial app visibility is missing")?;
    let config_path = project::create_config(&repository, Some(&initial_app))?;
    project::ignore_maypop_local(&repository)?;
    let response = http_request::json(
        http.post(format!("{}/cli/apps", trim_url(api_url))),
        &json!({
            "id": app_id,
            "name": &app_name,
            "description": initial_app.description.as_deref(),
            "visibility": &app_visibility,
            "linkAccess": initial_app.link_access.as_deref(),
        }),
    )?
    .send()
    .await
    .context("could not create the Maypop app")?;
    let created = successful_json_for::<CreateAppResponse>(reqwest::Method::POST, response).await?;
    let remote = app_repo_remote(api_url, &created.app_id)?;
    configure_repository(&repository, api_url, &created.app_id, &remote).with_context(|| {
        format!(
            "app {} was created, but the local Git repository could not be configured",
            created.app_id
        )
    })?;
    println!("Initialized Maypop app {} ({app_name}).", created.app_id);
    println!("Git remote: {remote}");
    println!("Build configuration: {}", config_path.display());
    println!("\nCommit your files normally, then run `maypop publish`.");
    Ok(())
}

/// Push the current Git HEAD and promote that exact commit as a new app version.
pub(crate) async fn publish(
    profile: Option<&str>,
    explicit_token: Option<TokenOverride<'_>>,
    changelog: Option<&str>,
    sandbox_build: bool,
    prebuilt_digest: Option<&str>,
) -> Result<()> {
    let repository = repository_root(std::env::current_dir()?)?;
    crate::policy::require_valid(&repository)?;
    let app_id = required_app_id(&repository)?.to_string();
    let api_url = required_git_config(&repository, API_URL_KEY)?;
    project::create_config(&repository, None)?;
    let rating = project::app_config(&repository)?.and_then(|config| config.content_rating);
    let token = required_token(&api_url, profile, explicit_token)?;
    let http = client(Some(&token))?;
    let remote = app_remote(&http, &repository, &api_url, &app_id).await?;
    let dirty = successful_isolated_git(&repository, &["status", "--porcelain"])?;
    if !dirty.is_empty() {
        bail!("the Git worktree is not clean; commit or stash changes before publishing");
    }
    let head = head_sha(&repository)?;
    let functions = crate::functions::build(&repository, sandbox_build)?;
    let resolved = project::resolve_build(&repository)?;
    let (build, verified_bundle) = if let Some(expected) = prebuilt_digest {
        let raw_output = repository.join(resolved.output_path());
        let plan = project::validate_output(&repository, &resolved).context(
            "prebuilt output validation failed for --prebuilt-digest; refusing unverified fallback build",
        )?;
        let bundle =
            bundle_upload::VerifiedBundle::open_and_verify(&raw_output, &plan.entry, expected)
                .context("prebuilt output verification failed for --prebuilt-digest")?
                .context(
                    "prebuilt output digest did not match --prebuilt-digest; refusing unverified fallback build",
                )?;
        (plan, Some(bundle))
    } else {
        (
            project::execute_build(&repository, &resolved, sandbox_build)?,
            None,
        )
    };
    if !isolated_git_output(
        &repository,
        &["diff", "--no-ext-diff", "--no-textconv", "--quiet"],
    )?
    .status
    .success()
        || !isolated_git_output(
            &repository,
            &[
                "diff",
                "--cached",
                "--no-ext-diff",
                "--no-textconv",
                "--quiet",
            ],
        )?
        .status
        .success()
    {
        bail!("the build modified tracked files; restore or commit them before publishing");
    }
    if verified_bundle.is_some() {
        println!(
            "Built {} output at {} (verified prebuilt).",
            build.framework,
            build.output_directory.display()
        );
    } else {
        println!(
            "Built {} output at {}.",
            build.framework,
            build.output_directory.display()
        );
    }

    let push_repository = repository.clone();
    let push_remote = remote.clone();
    let push_api_url = api_url.clone();
    let push_token = token.clone();
    let bundle_id = push_and_upload(
        move || push_head_to_app(&push_repository, &push_remote, &push_api_url, &push_token),
        || async {
            match verified_bundle {
                Some(bundle) => {
                    bundle_upload::upload_verified_bundle(
                        &http,
                        &api_url,
                        bundle,
                        &build.output_directory,
                        &build.entry,
                        build.routing,
                    )
                    .await
                }
                None => {
                    bundle_upload::upload_directory(
                        &http,
                        &api_url,
                        &build.output_directory,
                        &build.entry,
                        build.routing,
                    )
                    .await
                }
            }
        },
    )
    .await?;
    if let Some(rating) = rating {
        let response = http_request::json(
            http.put(format!("{}/cli/apps/{app_id}", trim_url(&api_url))),
            &json!({"contentRating": rating}),
        )?
        .send()
        .await
        .context("could not apply the content rating before publishing")?;
        rating_write_result(reqwest::Method::PUT, response).await?;
    }
    let published = publish_version(
        &http, &api_url, &app_id, &head, &bundle_id, changelog, functions,
    )
    .await?;
    if published.app_id != app_id || published.source_commit_sha.as_deref() != Some(head.as_str()) {
        bail!("Maypop returned a publish result for a different app or commit");
    }
    println!(
        "Published version {} from {}.",
        published.n,
        short_sha(&head)
    );
    if let Some(url) = web_app_url(&api_url, &app_id) {
        println!("Open it at {url}");
    }
    if published.product_proposals_created > 0 {
        println!(
            "Review pending changes with `maypop products proposals`. Approve a change with `maypop products approve <id>`."
        );
    }
    Ok(())
}

async fn push_and_upload<F, Fut>(
    push: impl FnOnce() -> Result<()> + Send + 'static,
    upload: F,
) -> Result<String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<String>>,
{
    let push_handle = tokio::task::spawn_blocking(push);
    let (push_join, upload_result) = tokio::join!(push_handle, upload());
    push_join
        .context("Git push task failed unexpectedly")?
        .context("Git push failed; fix the Git error and run `maypop publish` again")?;
    upload_result
}

async fn app_remote(
    http: &Client,
    repository: &Path,
    api_url: &str,
    app_id: &str,
) -> Result<String> {
    let user = current_user(http, api_url).await?;
    if user.git_user_id.is_empty() {
        bail!("your saved login predates Git access; run `maypop auth` again");
    }
    let expected_remote = git_remote_url(
        git_server_url(&user, api_url).as_str(),
        &user.git_user_id,
        app_id,
    )?;
    let legacy_remote = git_remote_url(
        &format!("{}/git", trim_url(api_url)),
        &user.git_user_id,
        app_id,
    )?;
    find_app_remote(
        repository,
        api_url,
        expected_remote.as_str(),
        legacy_remote.as_str(),
        app_id,
    )
}

fn head_sha(repository: &Path) -> Result<String> {
    let head = successful_isolated_git(repository, &["rev-parse", "HEAD"])?;
    if head.len() != 40 || !head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("Git HEAD is not a SHA-1 commit");
    }
    Ok(head)
}

/// Move a retired Maypop remote onto the app repository and push `HEAD`.
pub(crate) async fn migrate(
    profile: Option<&str>,
    explicit_token: Option<TokenOverride<'_>>,
) -> Result<()> {
    let repository = repository_root(std::env::current_dir()?)?;
    let app_id = required_app_id(&repository)?.to_string();
    let api_url = required_git_config(&repository, API_URL_KEY)?;
    let token = required_token(&api_url, profile, explicit_token)?;
    let http = client(Some(&token))?;
    let remote = app_remote(&http, &repository, &api_url, &app_id).await?;
    let head = head_sha(&repository)?;
    push_head_to_app(&repository, &remote, &api_url, &token)
        .context("Git push failed; fix the Git error and run `maypop migrate` again")?;
    println!(
        "Pushed {} to {}.",
        short_sha(&head),
        app_repo_remote(&api_url, &app_id)?
    );
    Ok(())
}

/// The web app serves on the API host minus its `api.` label
/// (`api.app.maypop.ai` -> `app.maypop.ai`); the app page is `/app/:appId`.
/// `None` for API hosts that don't follow that scheme (e.g. localhost).
pub(super) fn web_app_url(api_url: &str, app_id: &str) -> Option<String> {
    let web = http_request::web_origin(&Url::parse(api_url).ok()?)?;
    Some(format!(
        "{}/app/{app_id}",
        web.origin().ascii_serialization()
    ))
}

/// Show the connected app without changing local or remote state.
pub(crate) async fn info(
    profile: Option<&str>,
    explicit_token: Option<TokenOverride<'_>>,
) -> Result<()> {
    let connection = app_connection(profile, explicit_token)?;
    let response = connection
        .http
        .get(format!(
            "{}/cli/apps/{}",
            trim_url(&connection.api_url),
            connection.app_id
        ))
        .send()
        .await
        .context("could not load the Maypop app")?;
    let app = successful_json_for::<AppInfo>(reqwest::Method::GET, response).await?;
    print_app_info(&app, &connection.api_url);
    Ok(())
}

/// Apply the declarative `[app]` metadata to the connected app.
pub(crate) async fn apply(
    profile: Option<&str>,
    explicit_token: Option<TokenOverride<'_>>,
) -> Result<()> {
    let connection = app_connection(profile, explicit_token)?;
    let config = project::app_config(&connection.repository)?
        .context("maypop.toml has no [app] table; add one or run `maypop init` in a new project")?;
    let writes_rating = config.content_rating.is_some();
    let mut fields = serde_json::Map::new();
    if let Some(name) = config.name {
        fields.insert("name".into(), name.into());
    }
    if let Some(description) = config.description {
        fields.insert("description".into(), description.into());
    }
    if let Some(visibility) = config.visibility {
        fields.insert("visibility".into(), visibility.into());
    }
    if let Some(link_access) = config.link_access {
        fields.insert("linkAccess".into(), link_access.into());
    }
    if let Some(allow_remixing) = config.allow_remixing {
        fields.insert("allowRemixing".into(), allow_remixing.into());
    }
    if let Some(remix_only) = config.remix_only {
        fields.insert("remixOnly".into(), remix_only.into());
    }
    if let Some(orientation) = config.orientation {
        fields.insert("orientation".into(), orientation.into());
    }
    if let Some(rating) = config.content_rating {
        fields.insert("contentRating".into(), serde_json::to_value(rating)?);
    }
    if let Some(languages) = config.languages {
        fields.insert("languages".into(), languages.into());
    }
    if let Some(neutral) = config.language_neutral {
        fields.insert("languageNeutral".into(), neutral.into());
    }
    if let Some(tags) = config.tags {
        fields.insert("tags".into(), serde_json::to_value(tags)?);
    }
    if let Some(thumbnail) = config.thumbnail {
        let text = thumbnail.to_string_lossy();
        if let Some(name) = project::shelf_thumbnail_name(&text) {
            fields.insert("thumbnailShelf".into(), name.to_string().into());
        } else {
            let repository = std::fs::canonicalize(&connection.repository)?;
            let thumbnail = std::fs::canonicalize(repository.join(thumbnail))
                .context("could not resolve app.thumbnail")?;
            if !thumbnail.starts_with(&repository) {
                bail!("app.thumbnail must stay inside the Git repository");
            }
            println!("Uploading thumbnail {}...", thumbnail.display());
            let cid =
                bundle_upload::upload_image(&connection.http, &connection.api_url, &thumbnail)
                    .await?;
            fields.insert("thumbnailCid".into(), cid.into());
        }
    }
    if fields.is_empty() {
        bail!("maypop.toml [app] has no fields to apply");
    }
    let response = http_request::json(
        connection.http.put(format!(
            "{}/cli/apps/{}",
            trim_url(&connection.api_url),
            connection.app_id
        )),
        &fields,
    )?
    .send()
    .await
    .context("could not update the Maypop app")?;
    let app = if writes_rating {
        rating_write_result(reqwest::Method::PUT, response).await?
    } else {
        successful_json_for::<AppInfo>(reqwest::Method::PUT, response).await?
    };
    if let Some(warning) = super::shelf_thumbnail_warning(app.thumbnail_shelf.as_deref()) {
        eprintln!("Warning: {warning}");
    }
    println!("Applied app metadata from maypop.toml.\n");
    print_app_info(&app, &connection.api_url);
    Ok(())
}

/// Report API reachability and the identity represented by the current token.
pub(crate) async fn status(
    api_url: &str,
    profile: Option<&str>,
    explicit_token: Option<TokenOverride<'_>>,
) -> Result<()> {
    let api_url = trim_url(api_url);
    if let Some(profile) = profile {
        println!("Profile: {profile}");
    }
    println!("API: {api_url}");
    let plain = crate::http::client();
    match plain.get(format!("{api_url}/health")).send().await {
        Ok(response) if response.status().is_success() => println!("Backend: reachable"),
        Ok(response) => println!("Backend: unhealthy ({})", response.status()),
        Err(error) => println!("Backend: unreachable ({error})"),
    }

    let token = match explicit_token {
        Some(token) => Some(token.for_api(api_url)?.to_string()),
        None => credentials::token_for(api_url, profile)?,
    };
    let Some(token) = token else {
        println!("Authenticated: no");
        return Ok(());
    };
    let http = client(Some(&token))?;
    match current_user(&http, api_url).await {
        Ok(user) => {
            println!("Authenticated: yes");
            println!("Username: @{}", user.username);
            println!("Email: {}", user.email);
        }
        Err(error) => println!("Authenticated: no ({error})"),
    }
    Ok(())
}

async fn rating_write_result(
    method: reqwest::Method,
    response: reqwest::Response,
) -> Result<AppInfo> {
    let app = successful_json_for::<AppInfo>(method, response).await?;
    match app.content_rating.as_deref() {
        None => eprintln!(
            "Warning: content rating is not supported by this server yet; apply or publish again once it is supported."
        ),
        Some("general" | "mature") => {}
        Some(rating) => {
            bail!("the Maypop server returned an unexpected content rating: {rating:?}")
        }
    }
    Ok(app)
}

fn short_sha(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
}

fn print_app_info(app: &AppInfo, api_url: &str) {
    let name = app.name.trim();
    println!("App: {}", if name.is_empty() { "(untitled)" } else { name });
    println!("ID: {}", app.id);
    println!("Description: {}", app.description.as_deref().unwrap_or("—"));
    println!("Visibility: {}", app.visibility);
    println!("Link access: {}", app.link_access);
    println!(
        "Content rating: {}",
        app.content_rating.as_deref().unwrap_or("unknown")
    );
    println!(
        "Allow remixing: {}",
        if app.allow_remixing { "yes" } else { "no" }
    );
    println!(
        "Tags: {}",
        if app.tags.is_empty() {
            "—".into()
        } else {
            app.tags.join(", ")
        }
    );
    println!("Thumbnail: {}", app.thumbnail_cid.as_deref().unwrap_or("—"));
    println!(
        "Versions: latest {}, stable {}",
        app.latest_version, app.stable_version
    );
    println!("API: {}", trim_url(api_url));
}

#[derive(Deserialize, serde::Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
enum StagedRelease {
    Clear { deployed: usize },
    Staged { deployed: usize, batch: uuid::Uuid },
}

async fn publish_version(
    http: &Client,
    api_url: &str,
    app_id: &str,
    head: &str,
    bundle_id: &str,
    changelog: Option<&str>,
    functions: Option<serde_json::Value>,
) -> Result<PublishedVersion> {
    let mut payload = json!({"sourceCommitSha": head,"bundleId": bundle_id,"changelog": changelog});
    if let Some(bundle) = functions {
        let response = http
            .put(format!(
                "{}/apps/{app_id}/functions?stage=true",
                trim_url(api_url)
            ))
            .json(&bundle)
            .send()
            .await
            .context("could not stage server functions")?;
        let staged = successful_json_for::<StagedRelease>(reqwest::Method::PUT, response)
            .await
            .context("could not validate staged functions")?;
        match (&staged, bundle.as_object().map(|entries| entries.len())) {
            (StagedRelease::Clear { deployed: 0 }, Some(0)) => {}
            (StagedRelease::Staged { deployed, .. }, Some(count))
                if count > 0 && count == *deployed => {}
            _ => bail!("invalid function staging response"),
        }
        payload["functions"] = json!(staged);
    }
    let response = http_request::json(
        http.post(format!("{}/cli/apps/{app_id}/publish", trim_url(api_url))),
        &payload,
    )?
    .send()
    .await
    .context("could not publish the Maypop app")?;
    successful_json_for(reqwest::Method::POST, response).await
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };

    use super::*;

    #[tokio::test]
    async fn publish_preserves_clears_or_activates_the_exact_staged_batch() {
        let batch = uuid::Uuid::new_v4();
        for (functions, summary) in [
            (None, None),
            (
                Some(json!({})),
                Some(json!({"status":"clear","deployed":0})),
            ),
            (
                Some(json!({"hello":{"js":"guest"}})),
                Some(json!({"status":"staged","deployed":1,"batch":batch})),
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let request = |path: &str, response: serde_json::Value| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut reader = BufReader::new(&stream);
                    let mut lines = reader.by_ref().lines().map(|line| line.unwrap());
                    assert!(lines.next().unwrap().starts_with(path));
                    let headers = lines
                        .take_while(|line| !line.is_empty())
                        .collect::<Vec<_>>();
                    let len = headers
                        .iter()
                        .find_map(|h| {
                            h.to_lowercase()
                                .strip_prefix("content-length: ")
                                .map(|s| s.parse::<usize>().unwrap())
                        })
                        .unwrap();
                    let mut body = vec![0; len];
                    reader.read_exact(&mut body).unwrap();
                    write!(stream,"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response}",response.to_string().len()).unwrap();
                    serde_json::from_slice::<serde_json::Value>(&body).unwrap()
                };
                if let Some(release) = summary.clone() {
                    request("PUT /apps/app/functions?stage=true ", release);
                }
                let payload = request(
                    "POST /cli/apps/app/publish ",
                    json!({"appId":"app","n":1,"sourceCommitSha":"head"}),
                );
                assert_eq!(payload.get("functions"), summary.as_ref());
            });
            publish_version(
                &crate::http::client(),
                &url,
                "app",
                "head",
                "bundle",
                None,
                functions,
            )
            .await
            .unwrap();
            server.join().unwrap();
        }
    }

    #[tokio::test]
    async fn push_and_upload_overlaps_git_push_with_bundle_upload_and_prioritizes_push_error() {
        let (push_started_tx, push_started_rx) = tokio::sync::oneshot::channel();
        let (upload_started_tx, upload_started_rx) = std::sync::mpsc::channel();

        let bundle_id = push_and_upload(
            move || {
                let _ = push_started_tx.send(());
                upload_started_rx
                    .recv_timeout(std::time::Duration::from_secs(2))
                    .expect("upload should start before git push finishes");
                Ok(())
            },
            || async move {
                tokio::time::timeout(std::time::Duration::from_secs(2), push_started_rx)
                    .await
                    .expect("git push should start concurrently")
                    .expect("push channel");
                let _ = upload_started_tx.send(());
                Ok("bundle-123".to_owned())
            },
        )
        .await
        .expect("concurrent push and upload");
        assert_eq!(bundle_id, "bundle-123");

        let err = push_and_upload(
            || bail!("remote rejected"),
            || async { bail!("upload failed") },
        )
        .await
        .expect_err("push failure should win");
        assert!(
            err.to_string()
                .contains("Git push failed; fix the Git error and run `maypop publish` again"),
            "unexpected error: {err:#}"
        );
    }
}
