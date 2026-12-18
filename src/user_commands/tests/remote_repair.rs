use super::*;

#[test]
fn repository_configuration_uses_the_maypop_credential_helper() {
    let directory = std::env::temp_dir().join(format!("maypop-cli-git-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    run_git(&directory, &["init", "-b", "main"]).unwrap();

    configure_repository(
        &directory,
        "https://api.app.maypop.ai",
        "00000000-0000-0000-0000-000000000001",
        "http://localhost:3005/git/user_1/00000000-0000-0000-0000-000000000001",
    )
    .unwrap();

    assert_eq!(
        git_config(&directory, APP_ID_KEY).unwrap().as_deref(),
        Some("00000000-0000-0000-0000-000000000001")
    );
    assert_eq!(
        successful_git(&directory, &["remote", "get-url", MAYPOP_REMOTE]).unwrap(),
        "http://localhost:3005/git/user_1/00000000-0000-0000-0000-000000000001"
    );
    let helpers = successful_git(
        &directory,
        &[
            "config",
            "--local",
            "--get-all",
            "credential.http://localhost:3005.helper",
        ],
    )
    .unwrap();
    assert!(
        helpers
            .lines()
            .any(|line| line == "!maypop --url='https://api.app.maypop.ai' git-credential")
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_repairs_the_legacy_local_git_remote() {
    let directory = std::env::temp_dir().join(format!("maypop-cli-git-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    run_git(&directory, &["init", "-b", "main"]).unwrap();
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let app_remote = "http://localhost:3000/git/apps/app_1";
    configure_repository(&directory, "http://localhost:3000", "app_1", legacy).unwrap();

    find_app_remote(
        &directory,
        "http://localhost:3000",
        expected,
        legacy,
        "app_1",
    )
    .unwrap();
    assert_eq!(
        successful_git(&directory, &["remote", "get-url", MAYPOP_REMOTE]).unwrap(),
        app_remote
    );
    assert_eq!(
        successful_git(&directory, &["remote", "get-url", "--push", MAYPOP_REMOTE]).unwrap(),
        app_remote
    );
    let helpers = successful_git(
        &directory,
        &[
            "config",
            "--local",
            "--get-all",
            "credential.http://localhost:3000.helper",
        ],
    )
    .unwrap();
    assert!(
        helpers
            .lines()
            .any(|line| line == "!maypop --url='http://localhost:3000' git-credential")
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn public_fetch_does_not_accept_a_push_url_that_fails_to_canonicalize() {
    assert!(!remote_is_configured_for_app(
        &["http://127.0.0.1:18080/git/apps/app_1".into()],
        &[
            "https://evil.example/git/apps/app_1?x=1".into(),
            "http://user@evil.example/git/apps/app_1".into(),
        ],
        "http://localhost:3000",
        "app_1",
    ));
    assert!(!remote_is_configured_for_app(
        &["http://127.0.0.1:18080/git/apps/app_1".into()],
        &["http://localhost:3000/git/apps/app_1".into()],
        "http://user@localhost:3000",
        "app_1",
    ));
    assert!(!remote_is_configured_for_app(
        &["http://localhost:3005/git/user_1/app_1".into()],
        &["http://localhost:3005/git/user_1/app_1".into()],
        "http://localhost:3000",
        "app_1",
    ));
    assert!(!remote_is_configured_for_app(
        &[
            "http://localhost:3000/git/apps/app_1".into(),
            "https://github.com/someone/game.git".into(),
        ],
        &[
            "http://localhost:3000/git/apps/app_1".into(),
            "https://github.com/someone/game.git".into(),
        ],
        "http://localhost:3000",
        "app_1",
    ));
}

#[test]
fn publish_moves_the_git_server_per_user_remote_to_the_app_repo() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let app_remote = format!("{api}/git/apps/{app_id}");
    configure_repository(&directory, api, app_id, expected).unwrap();

    find_app_remote(&directory, api, expected, legacy, app_id).unwrap();
    assert_eq!(origin_urls(&directory), (app_remote.clone(), app_remote));
    let helpers = successful_git(
        &directory,
        &[
            "config",
            "--local",
            "--get-all",
            "credential.http://localhost:3000.helper",
        ],
    )
    .unwrap();
    assert!(
        helpers
            .lines()
            .any(|line| line == "!maypop --url='http://localhost:3000' git-credential")
    );
    assert!(
        git_config(&directory, "credential.http://localhost:3005.helper")
            .unwrap()
            .is_none()
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_moves_an_explicit_per_user_pushurl() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let app_remote = format!("{api}/git/apps/{app_id}");
    configure_repository(&directory, api, app_id, expected).unwrap();
    run_git(
        &directory,
        &["remote", "set-url", "--push", MAYPOP_REMOTE, expected],
    )
    .unwrap();
    assert_eq!(
        git_config_values(&directory, &format!("remote.{MAYPOP_REMOTE}.pushurl")).unwrap(),
        vec![expected.to_string()]
    );

    find_app_remote(&directory, api, expected, legacy, app_id).unwrap();
    assert_eq!(origin_urls(&directory), (app_remote.clone(), app_remote));
    assert!(
        git_config_values(&directory, &format!("remote.{MAYPOP_REMOTE}.pushurl"))
            .unwrap()
            .is_empty()
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_repairs_every_retired_remote_before_choosing() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let app_remote = format!("{api}/git/apps/{app_id}");
    configure_repository(&directory, api, app_id, &app_remote).unwrap();
    run_git(&directory, &["remote", "add", "later", expected]).unwrap();

    let chosen = find_app_remote(&directory, api, expected, legacy, app_id).unwrap();
    assert!(chosen == MAYPOP_REMOTE || chosen == "later");
    assert_eq!(
        successful_git(&directory, &["remote", "get-url", "later"]).unwrap(),
        app_remote
    );
    assert_eq!(
        git_config(&directory, "remote.later.url")
            .unwrap()
            .as_deref(),
        Some(app_remote.as_str())
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_does_not_rewrite_a_foreign_url_that_instead_of_maps_to_per_user() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let foreign = "https://example.com/other.git";
    configure_repository(&directory, api, app_id, foreign).unwrap();
    run_git(
        &directory,
        &[
            "config",
            "--local",
            &format!("url.{expected}.insteadOf"),
            foreign,
        ],
    )
    .unwrap();
    assert_eq!(
        successful_git(&directory, &["remote", "get-url", MAYPOP_REMOTE]).unwrap(),
        expected
    );

    assert_rejected_origin(&directory, api, expected, legacy, app_id);
    assert_eq!(
        git_config(&directory, &format!("remote.{MAYPOP_REMOTE}.url"))
            .unwrap()
            .as_deref(),
        Some(foreign)
    );

    std::fs::remove_dir_all(directory).unwrap();
}
