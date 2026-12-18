use super::*;

// Guards against a writable checkout app id changing API paths.
#[test]
fn checkout_app_id_must_be_a_uuid() {
    let directory = temp_git_repo();
    for value in [
        "",
        "../me",
        "app/publish",
        "?admin=true",
        "#fragment",
        "not-a-uuid",
    ] {
        run_git(&directory, &["config", "--local", APP_ID_KEY, value]).unwrap();
        let error = required_app_id(&directory).unwrap_err();
        assert!(error.to_string().contains(APP_ID_KEY));
    }
    let id = uuid::Uuid::new_v4();
    run_git(
        &directory,
        &[
            "config",
            "--local",
            APP_ID_KEY,
            &id.to_string().to_uppercase(),
        ],
    )
    .unwrap();
    assert_eq!(required_app_id(&directory).unwrap(), id);
    std::fs::remove_dir_all(directory).unwrap();
}

// Guards against sending token overrides to an API origin changed in Git config.
#[test]
fn token_override_requires_a_recognized_or_explicit_api_origin() {
    with_saved_profiles(|| {
        let api = "https://api.example.com";
        let token = TokenOverride {
            token: "test-token",
            explicit_url: None,
        };
        assert!(required_token(api, None, Some(token)).is_err());
        assert_eq!(
            required_token(credentials::DEFAULT_API_URL, None, Some(token)).unwrap(),
            token.token
        );
        let explicit = TokenOverride {
            explicit_url: Some(api),
            ..token
        };
        assert_eq!(
            required_token(api, None, Some(explicit)).unwrap(),
            token.token
        );
        assert!(required_token("https://other.example.com", None, Some(explicit)).is_err());

        credentials::save("test", example_login(api, "saved-token", "user")).unwrap();
        assert_eq!(
            required_token("https://API.example.com:443/", None, Some(token)).unwrap(),
            token.token
        );
        for other in [
            "http://api.example.com",
            "https://api.example.com:444",
            "https://other.example.com",
        ] {
            assert!(required_token(other, None, Some(token)).is_err());
        }
    });
}

#[test]
fn credential_protocol_parser_ignores_unknown_fields() {
    let request = credential_request(
        "protocol=https\nhost=api.app.maypop.ai\npath=git/user_1/app\nwwwauth[]=Basic\n",
    )
    .unwrap();
    assert_eq!(request.0, "https://api.app.maypop.ai");
    assert_eq!(request.1, "git/user_1/app");

    let user = CredentialUser {
        id: "id".into(),
        username: "user".into(),
        name: None,
        email: "user@example.com".into(),
        git_user_id: "user_1".into(),
        git_server_url: "https://api.app.maypop.ai/git".into(),
    };
    assert!(credential_matches(&user, "git/user_1/app", Some("app_1")));
    assert!(!credential_matches(&user, "git/user_2/app", Some("app_1")));
    assert!(credential_matches(&user, "git/apps/app_1", Some("app_1")));
    assert!(!credential_matches(&user, "git/apps/other", Some("app_1")));
    assert!(!credential_matches(&user, "git/apps/app_1", None));
    assert!(!credential_matches(&user, "git/apps/app_10", Some("app_1")));
    assert!(!credential_matches(
        &user,
        "git/apps/app_1/extra",
        Some("app_1")
    ));
}

#[test]
fn api_origin_rejects_credentials_query_fragment_and_path() {
    assert!(api_origin("http://user@localhost:3000").is_err());
    assert!(api_origin("http://localhost:3000/?x=1").is_err());
    assert!(api_origin("http://localhost:3000/#frag").is_err());
    assert!(api_origin("http://localhost:3000/v1").is_err());
    assert_eq!(
        api_origin("http://localhost:3000/").unwrap(),
        "http://localhost:3000"
    );
}

#[test]
fn credential_login_prefers_the_default_profile_for_the_app_repo_path() {
    with_saved_profiles(|| {
        let api = "http://localhost:3000";
        credentials::save("alpha", example_login(api, "token-alpha", "user_a")).unwrap();
        credentials::save("zeta", example_login(api, "token-zeta", "user_z")).unwrap();
        credentials::set_default("zeta").unwrap();

        let apps = credential_login(api, None, "git/apps/app_1", Some("app_1"))
            .unwrap()
            .unwrap();
        assert_eq!(apps.token, "token-zeta");

        let per_user = credential_login(api, None, "git/user_a/app_1", Some("app_1"))
            .unwrap()
            .unwrap();
        assert_eq!(per_user.token, "token-alpha");

        let named = credential_login(api, Some("alpha"), "git/apps/app_1", Some("app_1"))
            .unwrap()
            .unwrap();
        assert_eq!(named.token, "token-alpha");

        let missing =
            credential_login(api, Some("missing"), "git/apps/app_1", Some("app_1")).unwrap();
        assert!(missing.is_none());
    });
}
