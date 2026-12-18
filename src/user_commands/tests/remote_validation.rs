use super::*;

#[test]
fn git_remote_uses_the_server_url() {
    let url = git_remote_url(
        "https://api.app.maypop.ai/git/",
        "user_123",
        "00000000-0000-0000-0000-000000000001",
    )
    .unwrap();
    assert_eq!(
        url.as_str(),
        "https://api.app.maypop.ai/git/user_123/00000000-0000-0000-0000-000000000001"
    );
}

#[test]
fn publish_accepts_the_app_repo_origin_without_rewriting_it() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let origin = format!("{api}/git/apps/{app_id}");
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    configure_repository(&directory, api, app_id, &origin).unwrap();

    find_app_remote(&directory, api, expected, legacy, app_id).unwrap();
    assert_eq!(origin_urls(&directory), (origin.clone(), origin));

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_accepts_a_public_fetch_url_with_the_api_push_url() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let fetch = format!("http://127.0.0.1:18080/git/apps/{app_id}");
    let push = format!("{api}/git/apps/{app_id}");
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    configure_repository(&directory, api, app_id, &fetch).unwrap();
    run_git(
        &directory,
        &["remote", "set-url", "--push", MAYPOP_REMOTE, &push],
    )
    .unwrap();

    find_app_remote(&directory, api, expected, legacy, app_id).unwrap();
    assert_eq!(
        successful_git(&directory, &["remote", "get-url", MAYPOP_REMOTE]).unwrap(),
        fetch
    );
    assert_eq!(
        successful_git(&directory, &["remote", "get-url", "--push", MAYPOP_REMOTE]).unwrap(),
        push
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn extra_fetch_url_is_not_rewritten() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    configure_repository(&directory, api, app_id, expected).unwrap();
    run_git(
        &directory,
        &[
            "remote",
            "set-url",
            "--add",
            MAYPOP_REMOTE,
            "https://github.com/someone/game.git",
        ],
    )
    .unwrap();
    let before = git_config_values(&directory, &format!("remote.{MAYPOP_REMOTE}.url")).unwrap();
    assert_eq!(before.len(), 2);

    assert_rejected_origin(&directory, api, expected, legacy, app_id);
    assert_eq!(
        git_config_values(&directory, &format!("remote.{MAYPOP_REMOTE}.url")).unwrap(),
        before
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn global_pushurl_does_not_select_the_app_remote() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let origin = format!("{api}/git/apps/{app_id}");
    configure_repository(&directory, api, app_id, &origin).unwrap();
    let global =
        std::env::temp_dir().join(format!("maypop-cli-gitconfig-{}", uuid::Uuid::new_v4()));
    std::fs::write(
        &global,
        "[remote \"maypop\"]\n\tpushurl = https://example.com/other.git\n",
    )
    .unwrap();
    TEST_GIT_CONFIG_GLOBAL.with(|cell| *cell.borrow_mut() = Some(global.clone()));
    let pushed = git_push_urls(&directory, MAYPOP_REMOTE).unwrap();
    let error = find_app_remote(&directory, api, expected, legacy, app_id).unwrap_err();
    TEST_GIT_CONFIG_GLOBAL.with(|cell| *cell.borrow_mut() = None);
    assert_eq!(pushed, ["https://example.com/other.git"]);
    assert!(
        error
            .to_string()
            .contains("no Git remote points at this Maypop app")
    );
    assert_eq!(
        git_config(&directory, &format!("remote.{MAYPOP_REMOTE}.url"))
            .unwrap()
            .as_deref(),
        Some(origin.as_str())
    );
    assert!(
        git_config(&directory, &format!("remote.{MAYPOP_REMOTE}.pushurl"))
            .unwrap()
            .is_none()
    );

    std::fs::remove_dir_all(directory).unwrap();
    let _ = std::fs::remove_file(global);
}

#[test]
fn publish_rejects_a_foreign_origin() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    configure_repository(&directory, api, app_id, "https://example.com/other.git").unwrap();

    assert_rejected_origin(&directory, api, expected, legacy, app_id);

    std::fs::remove_dir_all(directory).unwrap();
}

// A repository whose `origin` lives elsewhere (GitHub, GitLab) must still
// publish through whichever remote points at the app.
#[test]
fn publish_finds_the_app_remote_beside_a_foreign_origin() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    run_git(
        &directory,
        &["remote", "add", "origin", "git@github.com:someone/game.git"],
    )
    .unwrap();
    configure_repository(&directory, api, app_id, expected).unwrap();

    assert_eq!(
        find_app_remote(&directory, api, expected, legacy, app_id).unwrap(),
        MAYPOP_REMOTE
    );
    assert_eq!(
        successful_git(&directory, &["remote", "get-url", "origin"]).unwrap(),
        "git@github.com:someone/game.git"
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_rejects_an_app_repo_path_on_an_unrelated_host() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let foreign = format!("https://example.com/git/apps/{app_id}");
    configure_repository(&directory, api, app_id, &foreign).unwrap();

    assert_rejected_origin(&directory, api, expected, legacy, app_id);
    assert_eq!(origin_urls(&directory), (foreign.clone(), foreign));

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_rejects_a_different_app_on_the_api_apps_host() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let origin = format!("{api}/git/apps/other-app");
    configure_repository(&directory, api, app_id, &origin).unwrap();

    assert_rejected_origin(&directory, api, expected, legacy, app_id);
    assert_eq!(origin_urls(&directory), (origin.clone(), origin));

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_rejects_an_api_apps_push_url_with_the_wrong_fetch_path() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let push = format!("{api}/git/apps/{app_id}");
    configure_repository(&directory, api, app_id, "http://127.0.0.1:18080/other.git").unwrap();
    for fetch in [
        "http://127.0.0.1:18080/other.git".to_string(),
        "http://127.0.0.1:18080/git/apps/other-app".to_string(),
    ] {
        run_git(&directory, &["remote", "set-url", MAYPOP_REMOTE, &fetch]).unwrap();
        run_git(
            &directory,
            &["remote", "set-url", "--push", MAYPOP_REMOTE, &push],
        )
        .unwrap();
        assert_rejected_origin(&directory, api, expected, legacy, app_id);
        assert_eq!(origin_urls(&directory), (fetch, push.clone()));
    }

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_rejects_a_mismatched_push_url_on_an_accepted_fetch() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let origin = format!("{api}/git/apps/{app_id}");
    configure_repository(&directory, api, app_id, &origin).unwrap();
    run_git(
        &directory,
        &[
            "remote",
            "set-url",
            "--push",
            MAYPOP_REMOTE,
            "https://example.com/other.git",
        ],
    )
    .unwrap();

    assert_rejected_origin(&directory, api, expected, legacy, app_id);

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_rejects_a_mismatched_push_url_on_the_git_server_origin() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    configure_repository(&directory, api, app_id, expected).unwrap();
    for push in [
        "https://example.com/other.git".to_string(),
        format!("{api}/git/apps/{app_id}"),
    ] {
        run_git(&directory, &["remote", "set-url", MAYPOP_REMOTE, expected]).unwrap();
        run_git(
            &directory,
            &["remote", "set-url", "--push", MAYPOP_REMOTE, &push],
        )
        .unwrap();
        assert_rejected_origin(&directory, api, expected, legacy, app_id);
        assert_eq!(origin_urls(&directory), (expected.to_string(), push));
    }

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_rejects_an_extra_push_url() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let origin = format!("{api}/git/apps/{app_id}");
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    configure_repository(&directory, api, app_id, &origin).unwrap();
    run_git(
        &directory,
        &["remote", "set-url", "--push", MAYPOP_REMOTE, &origin],
    )
    .unwrap();
    run_git(
        &directory,
        &[
            "remote",
            "set-url",
            "--add",
            "--push",
            MAYPOP_REMOTE,
            "https://example.com/other.git",
        ],
    )
    .unwrap();
    let push_urls = successful_git(
        &directory,
        &["remote", "get-url", "--all", "--push", MAYPOP_REMOTE],
    )
    .unwrap();
    assert!(push_urls.lines().any(|line| line == origin));
    assert!(
        push_urls
            .lines()
            .any(|line| line == "https://example.com/other.git")
    );

    assert_rejected_origin(&directory, api, expected, legacy, app_id);
    assert_eq!(
        successful_git(&directory, &["remote", "get-url", MAYPOP_REMOTE]).unwrap(),
        origin
    );
    assert_eq!(
        successful_git(
            &directory,
            &["remote", "get-url", "--all", "--push", MAYPOP_REMOTE],
        )
        .unwrap(),
        push_urls
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_does_not_repair_legacy_fetch_when_push_url_differs() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    configure_repository(&directory, api, app_id, legacy).unwrap();
    run_git(
        &directory,
        &[
            "remote",
            "set-url",
            "--push",
            MAYPOP_REMOTE,
            "https://example.com/other.git",
        ],
    )
    .unwrap();

    assert_rejected_origin(&directory, api, expected, legacy, app_id);
    assert_eq!(
        origin_urls(&directory),
        (
            legacy.to_string(),
            "https://example.com/other.git".to_string()
        )
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_accepts_a_trailing_slash_on_the_app_repo_push_url() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let origin = format!("{api}/git/apps/{app_id}");
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    configure_repository(&directory, api, app_id, &origin).unwrap();
    run_git(
        &directory,
        &[
            "remote",
            "set-url",
            "--push",
            MAYPOP_REMOTE,
            &format!("{origin}/"),
        ],
    )
    .unwrap();

    find_app_remote(&directory, api, expected, legacy, app_id).unwrap();
    assert_eq!(
        origin_urls(&directory),
        (origin.clone(), format!("{origin}/"))
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn publish_rejects_a_query_on_the_app_repo_remote() {
    let directory = temp_git_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let origin = format!("{api}/git/apps/{app_id}?x=1");
    configure_repository(&directory, api, app_id, &origin).unwrap();

    assert_rejected_origin(&directory, api, expected, legacy, app_id);
    assert_eq!(origin_urls(&directory), (origin.clone(), origin));

    std::fs::remove_dir_all(directory).unwrap();
}
