use super::*;

#[test]
fn init_uses_configured_app_metadata() {
    let configured = project::AppConfig {
        name: Some("Configured app".into()),
        description: Some("Configured description".into()),
        visibility: Some("unlisted".into()),
        link_access: Some("use".into()),
        allow_remixing: Some(false),
        remix_only: None,
        orientation: None,
        content_rating: Some(project::ContentRating::Mature),
        tags: Some(vec!["design".into()]),
        languages: None,
        language_neutral: None,
        thumbnail: Some("assets/thumbnail.png".into()),
    };

    let resolved = resolve_initial_app(
        Path::new("/tmp/directory-name"),
        Some(configured.clone()),
        None,
        None,
        None,
    )
    .unwrap();

    assert_eq!(resolved, configured);
}

#[test]
fn init_flags_override_configured_creation_metadata() {
    let configured = project::AppConfig {
        name: Some("Configured app".into()),
        description: Some("Configured description".into()),
        visibility: Some("unlisted".into()),
        link_access: Some("view".into()),
        allow_remixing: Some(false),
        remix_only: None,
        orientation: None,
        content_rating: None,
        tags: Some(vec!["design".into()]),
        languages: None,
        language_neutral: None,
        thumbnail: None,
    };

    let resolved = resolve_initial_app(
        Path::new("/tmp/directory-name"),
        Some(configured),
        Some("CLI app"),
        Some("CLI description"),
        Some("public"),
    )
    .unwrap();

    assert_eq!(resolved.name.as_deref(), Some("CLI app"));
    assert_eq!(resolved.description.as_deref(), Some("CLI description"));
    assert_eq!(resolved.visibility.as_deref(), Some("public"));
    assert_eq!(resolved.link_access.as_deref(), Some("view"));
    assert_eq!(resolved.allow_remixing, Some(false));
    assert_eq!(resolved.tags, Some(vec!["design".into()]));
}

#[test]
fn init_defaults_metadata_without_configuration_or_flags() {
    let resolved =
        resolve_initial_app(Path::new("/tmp/directory-name"), None, None, None, None).unwrap();

    assert_eq!(resolved.name.as_deref(), Some("directory-name"));
    assert_eq!(resolved.description, None);
    assert_eq!(resolved.visibility.as_deref(), Some("private"));
    assert_eq!(resolved.link_access.as_deref(), Some("request"));
    assert_eq!(resolved.allow_remixing, Some(true));
    assert_eq!(resolved.tags, Some(Vec::new()));
    assert_eq!(resolved.thumbnail, None);
}

#[test]
fn init_as_public_lets_signed_in_visitors_save_by_default() {
    let resolved = resolve_initial_app(
        Path::new("/tmp/directory-name"),
        None,
        None,
        None,
        Some("public"),
    )
    .unwrap();

    assert_eq!(resolved.link_access.as_deref(), Some("use"));
}

#[test]
fn web_app_url_opens_the_web_app_the_api_belongs_to() {
    assert_eq!(
        web_app_url("https://api.app.maypop.ai/", "a1").as_deref(),
        Some("https://app.maypop.ai/app/a1")
    );
    assert_eq!(
        web_app_url("https://api.dev.maypop.ai", "a1").as_deref(),
        Some("https://dev.maypop.ai/app/a1")
    );
    assert_eq!(
        web_app_url("http://localhost:3000", "a1").as_deref(),
        Some("http://localhost:1420/app/a1")
    );
}
