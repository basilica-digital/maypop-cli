use super::*;

#[test]
fn init_ignores_maypop_machine_files_in_maypop_only() {
    let directory = std::env::temp_dir().join(format!("maypop-ignore-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(directory.join(".maypop/publish")).unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(&directory)
            .output()
            .unwrap()
    };
    assert!(git(&["init", "-q"]).status.success());
    std::fs::write(directory.join(".gitignore"), "node_modules\n").unwrap();

    ignore_maypop_local(&directory).unwrap();
    let first = std::fs::read_to_string(directory.join(".maypop/.gitignore")).unwrap();
    ignore_maypop_local(&directory).unwrap();

    let root = std::fs::read_to_string(directory.join(".gitignore")).unwrap();
    let scoped = std::fs::read_to_string(directory.join(".maypop/.gitignore")).unwrap();
    let ignored = |path: &str| git(&["check-ignore", "-q", path]).status.success();
    let checks = [
        ".maypop/local/dev.json",
        ".maypop/local/.lock",
        ".maypop/kv-policy.json",
        ".maypop/publish/index.html",
    ]
    .map(|path| (path, ignored(path)));
    std::fs::remove_dir_all(&directory).unwrap();

    assert_eq!(root, "node_modules\n");
    assert_eq!(first, "# Maypop SDK files for this machine\n/local/\n");
    assert_eq!(scoped, first);
    assert_eq!(
        checks,
        [
            (".maypop/local/dev.json", true),
            (".maypop/local/.lock", true),
            (".maypop/kv-policy.json", false),
            (".maypop/publish/index.html", false),
        ]
    );
}

#[test]
fn init_keeps_an_existing_maypop_gitignore() {
    let directory = std::env::temp_dir().join(format!("maypop-ignore-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(directory.join(".maypop")).unwrap();
    std::fs::write(directory.join(".maypop/.gitignore"), "kv.json").unwrap();
    ignore_maypop_local(&directory).unwrap();
    let scoped = std::fs::read_to_string(directory.join(".maypop/.gitignore")).unwrap();
    std::fs::write(directory.join(".maypop/.gitignore"), "local/\n").unwrap();
    ignore_maypop_local(&directory).unwrap();
    let unanchored = std::fs::read_to_string(directory.join(".maypop/.gitignore")).unwrap();
    std::fs::remove_dir_all(&directory).unwrap();

    assert_eq!(scoped, "kv.json\n/local/\n");
    assert_eq!(unanchored, "local/\n");
}

#[test]
fn output_paths_cannot_escape_the_repository() {
    assert!(require_safe_relative_path(Path::new("dist"), "output").is_ok());
    assert!(require_safe_relative_path(Path::new("../dist"), "output").is_err());
    assert!(require_safe_relative_path(Path::new("/tmp/dist"), "output").is_err());
}

#[test]
fn init_configuration_records_the_detected_adapter() {
    let directory = std::env::temp_dir().join(format!("maypop-project-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("package.json"),
        r#"{"devDependencies":{"@rsbuild/core":"2"}}"#,
    )
    .unwrap();

    let app = AppConfig {
        name: Some("Rsbuild example".into()),
        description: Some("An example app".into()),
        visibility: Some("private".into()),
        link_access: Some("request".into()),
        allow_remixing: Some(true),
        remix_only: Some(true),
        orientation: Some("landscape".into()),
        content_rating: Some(ContentRating::General),
        languages: Some(vec!["pt".into()]),
        language_neutral: Some(false),
        tags: Some(vec!["example".into()]),
        thumbnail: None,
    };
    let path = create_config(&directory, Some(&app)).unwrap();
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        concat!(
            "[app]\n",
            "name = \"Rsbuild example\"\n",
            "description = \"An example app\"\n",
            "visibility = \"private\"\n",
            "link_access = \"request\"\n",
            "allow_remixing = true\n",
            "remix_only = true\n",
            "orientation = \"landscape\"\n",
            "content_rating = \"general\"\n",
            "language_neutral = false\n",
            "languages = [\"pt\"]\n",
            "tags = [\"example\"]\n",
            "\n[build]\n",
            "framework = \"rsbuild\"\n",
        )
    );
    assert_eq!(
        load_config(&directory).unwrap().build.framework,
        Framework::Rsbuild
    );
    assert_eq!(app_config(&directory).unwrap(), Some(app));

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn existing_app_configuration_is_not_rewritten() {
    let directory = std::env::temp_dir().join(format!("maypop-project-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join(CONFIG_FILE);
    let original = concat!(
        "# Keep this comment and ordering.\n",
        "[build]\n",
        "framework = \"static\"\n",
        "\n[app]\n",
        "visibility = \"unlisted\"\n",
        "name = \"Configured app\"\n",
    );
    std::fs::write(&path, original).unwrap();

    let configured = existing_app_config(&directory).unwrap().unwrap();
    assert_eq!(configured.name.as_deref(), Some("Configured app"));
    assert_eq!(configured.visibility.as_deref(), Some("unlisted"));

    let replacement = AppConfig {
        name: Some("CLI override".into()),
        visibility: Some("public".into()),
        ..AppConfig::default()
    };
    create_config(&directory, Some(&replacement)).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn content_rating_accepts_known_values_and_rejects_unknown_values() {
    for (raw, expected) in [
        ("general", ContentRating::General),
        ("mature", ContentRating::Mature),
    ] {
        let document = format!("[app]\ncontent_rating = \"{raw}\"\n")
            .parse()
            .unwrap();
        assert_eq!(
            parse_app_config(&document).unwrap().unwrap().content_rating,
            Some(expected)
        );
    }
    let document = "[app]\ncontent_rating = \"adult\"\n".parse().unwrap();
    let error = parse_app_config(&document).unwrap_err().to_string();
    assert!(
        error.contains("app.content_rating must be general or mature"),
        "{error}"
    );
    let document = "[app]\ncontent_rating = 18\n".parse().unwrap();
    assert!(
        parse_app_config(&document)
            .unwrap_err()
            .to_string()
            .contains("app.content_rating must be a string")
    );
    let document = "[app]\nname = \"app\"\n".parse().unwrap();
    assert_eq!(
        parse_app_config(&document).unwrap().unwrap().content_rating,
        None
    );
}

fn with_shelf_flag(value: Option<&str>, check: impl FnOnce() + std::panic::UnwindSafe) {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    let previous = crate::auth::shelf_folder_flag();
    match value {
        Some(value) => {
            // SAFETY: LOCK orders this module's tests. It does not cover other threads calling
            // std::env. The restore below writes the captured value back before the lock drops.
            unsafe { std::env::set_var("MAYPOP_SHELF_ENABLED", value) }
        }
        None => {
            // SAFETY: LOCK orders this module's tests. It does not cover other threads calling
            // std::env. The restore below writes the captured value back before the lock drops.
            unsafe { std::env::remove_var("MAYPOP_SHELF_ENABLED") }
        }
    }
    let result = std::panic::catch_unwind(check);
    match previous {
        Some(value) => {
            // SAFETY: LOCK is still held and only orders this module's tests. This writes back the
            // value captured before the test wrote MAYPOP_SHELF_ENABLED.
            unsafe { std::env::set_var("MAYPOP_SHELF_ENABLED", value) }
        }
        None => {
            // SAFETY: LOCK is still held and only orders this module's tests. This writes back the
            // value captured before the test wrote MAYPOP_SHELF_ENABLED.
            unsafe { std::env::remove_var("MAYPOP_SHELF_ENABLED") }
        }
    }
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

// INTENT(shelf_thumbnail_is_refused_while_the_env_is_unset): Storing
// `/_shelf/images/hero.png` while MAYPOP_SHELF_ENABLED is unset.
#[test]
fn shelf_thumbnail_is_refused_while_the_env_is_unset() {
    with_shelf_flag(None, || {
        let document = "[app]\nthumbnail = \"/_shelf/images/hero.png\"\n"
            .parse()
            .unwrap();
        let error = parse_app_config(&document).unwrap_err().to_string();
        assert!(
            error.contains("refused while the shelf folder is off"),
            "{error}"
        );
    });
}

// INTENT(shelf_thumbnail_parses_when_the_env_is_on): Accepting
// `/_shelf/images/hero.png` only when MAYPOP_SHELF_ENABLED is exactly `1`.
#[test]
fn shelf_thumbnail_parses_when_the_env_is_on() {
    with_shelf_flag(Some("1"), || {
        let document = "[app]\nthumbnail = \"/_shelf/images/hero.png\"\n"
            .parse()
            .unwrap();
        let thumbnail = parse_app_config(&document)
            .unwrap()
            .unwrap()
            .thumbnail
            .unwrap();
        assert_eq!(
            shelf_thumbnail_name(thumbnail.to_str().unwrap()),
            Some("images/hero.png")
        );
        let document = "[app]\nthumbnail = \"/tmp/cover.png\"\n".parse().unwrap();
        assert!(parse_app_config(&document).is_err());
        let document = "[app]\nthumbnail = \"/_shelf/images/../hero.png\"\n"
            .parse()
            .unwrap();
        assert!(parse_app_config(&document).is_err());
    });
    with_shelf_flag(Some("true"), || {
        let document = "[app]\nthumbnail = \"/_shelf/images/hero.png\"\n"
            .parse()
            .unwrap();
        let error = parse_app_config(&document).unwrap_err().to_string();
        assert!(
            error.contains("refused while the shelf folder is off"),
            "{error}"
        );
    });
}

#[test]
fn sandboxed_build_does_not_pass_the_callback_dir_or_a_token_fd() {
    let args = helper_build_args(
        "npm",
        &["run".into(), "build".into()],
        Path::new("/app"),
        BuildNetwork::Isolated,
    );
    assert_eq!(args[..2], ["--cwd", "/app"]);
    assert!(!args.iter().any(|arg| arg == "--state"));
    assert!(!args.iter().any(|arg| arg.contains("token-fd")
        || arg.contains("MAYPOP_TOKEN")
        || arg.contains("maypop-eve")));
    let dash = args.iter().position(|arg| arg == "--").unwrap();
    assert_eq!(&args[dash..], ["--", "npm", "run", "build"]);
}

#[test]
fn helper_build_args_passes_dynamic_denies_and_framework_network_policy() {
    let root = std::env::temp_dir().join(format!("maypop-deny-{}", uuid::Uuid::new_v4()));
    let repo = root.join("app");
    let mcp = root.join(".maypop-mcp");
    let custom_cfg = root.join("custom-config");
    let xdg = root.join("xdg");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&mcp).unwrap();

    let cfg_str = custom_cfg.display().to_string();
    let xdg_str = xdg.display().to_string();
    let xdg_maypop = xdg.join("maypop").display().to_string();
    let mcp_str = mcp.display().to_string();

    with_build_secrets(
        &[
            ("MAYPOP_CONFIG_DIR", &cfg_str),
            ("XDG_CONFIG_HOME", &xdg_str),
        ],
        || {
            let isolated = helper_build_args(
                "pnpm",
                &["run".into(), "build".into()],
                &repo,
                BuildNetwork::Isolated,
            );
            assert!(isolated.contains(&"--unshare-net".to_string()));
            let deny_targets: Vec<&str> = isolated
                .windows(2)
                .filter_map(|pair| (pair[0] == "--deny").then_some(pair[1].as_str()))
                .collect();
            assert!(deny_targets.contains(&cfg_str.as_str()), "{deny_targets:?}");
            assert!(
                deny_targets.contains(&xdg_maypop.as_str()),
                "{deny_targets:?}"
            );
            assert!(deny_targets.contains(&mcp_str.as_str()), "{deny_targets:?}");
            assert!(
                isolated
                    .windows(3)
                    .any(|w| w == ["--setenv", "MAYPOP_AGENT_SANDBOX_INNER", "1"])
            );

            let shared = helper_build_args(
                "pnpm",
                &["run".into(), "build".into()],
                &repo,
                BuildNetwork::Shared,
            );
            assert!(!shared.contains(&"--unshare-net".to_string()));
        },
    );

    assert_eq!(
        build_network_for_framework(Framework::Next),
        BuildNetwork::Shared
    );
    for framework in [Framework::Vite, Framework::Rsbuild, Framework::Static] {
        assert_eq!(
            build_network_for_framework(framework),
            BuildNetwork::Isolated
        );
    }

    std::fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn a_non_eve_build_does_not_invoke_maypop_userns_bwrap() {
    let directory = std::env::temp_dir().join(format!("maypop-userns-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let helper = directory.join("maypop-userns-bwrap");
    std::fs::write(&helper, []).unwrap();
    let mut permissions = std::fs::metadata(&helper).unwrap().permissions();
    permissions.set_mode(0o4755);
    std::fs::set_permissions(&helper, permissions).unwrap();
    set_userns_bwrap_path(Some(helper));
    let result = std::panic::catch_unwind(|| {
        assert!(userns_bwrap_ready());
        let cmd = sandboxed_build(
            "/usr/bin/env",
            &["run".into(), "build".into()],
            Path::new("/tmp"),
            false,
            BuildNetwork::Isolated,
        )
        .unwrap();
        assert_eq!(cmd.get_program(), "/usr/bin/env");
        let args: Vec<_> = cmd.get_args().map(|arg| arg.to_string_lossy()).collect();
        assert_eq!(args, ["run", "build"]);
    });
    set_userns_bwrap_path(None);
    std::fs::remove_dir_all(&directory).unwrap();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

#[cfg(unix)]
#[test]
fn an_eve_build_fails_when_the_setuid_helper_is_missing() {
    let secrets = [
        ("MAYPOP_TOKEN", "eve-child-must-not-see-token"),
        ("MAYPOP_TOKEN_FD", "eve-child-must-not-see-token-fd"),
        ("MAYPOP_EVE_SESSION", "eve-child-must-not-see-session"),
        (
            "MAYPOP_EVE_CALLBACK_TOKEN",
            "eve-child-must-not-see-callback",
        ),
        ("MAYPOP_BRIDGE_TOKEN", "eve-child-must-not-see-bridge"),
    ];
    let directory = std::env::temp_dir().join(format!("maypop-eve-build-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let marker = directory.join("ran");
    let program = directory.join("build-cmd");
    std::fs::write(&program, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
    let mut permissions = std::fs::metadata(&program).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&program, permissions).unwrap();
    set_userns_bwrap_path(None);
    let fd = token_pipe("eve-child-must-not-see-fd-token");
    let read = crate::token_from_fd(Some(fd));
    assert_eq!(read.as_deref(), Some("eve-child-must-not-see-fd-token"));
    assert!(!token_fd_is_open(fd));
    std::fs::write(directory.join("maypop.toml"), "[functions]").unwrap();
    with_build_secrets(&secrets, || {
        assert!(crate::functions::build(&directory, true).is_err());
        let error = sandboxed_build(
            program.to_str().unwrap(),
            &[],
            &directory,
            true,
            BuildNetwork::Isolated,
        )
        .unwrap_err();
        assert!(!marker.exists(), "{error}");
    });
    std::fs::remove_dir_all(&directory).unwrap();
}

#[cfg(unix)]
fn token_pipe(token: &str) -> i32 {
    use std::{
        io::Write,
        os::{fd::IntoRawFd, unix::net::UnixStream},
    };
    let (rx, mut tx) = UnixStream::pair().unwrap();
    tx.write_all(token.as_bytes()).unwrap();
    drop(tx);
    rx.into_raw_fd()
}

#[cfg(unix)]
fn token_fd_is_open(fd: i32) -> bool {
    std::path::Path::new(&format!("/proc/self/fd/{fd}")).exists()
}

fn with_build_secrets(secrets: &[(&str, &str)], check: impl FnOnce() + std::panic::UnwindSafe) {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    for (key, value) in secrets {
        // SAFETY: LOCK orders this module's tests. It does not cover other threads calling
        // std::env. The restore below removes these keys before the lock drops.
        unsafe { std::env::set_var(key, value) }
    }
    let result = std::panic::catch_unwind(check);
    for (key, _) in secrets {
        // SAFETY: LOCK is still held and only orders this module's tests. These keys were not
        // in the process environment when the test started.
        unsafe { std::env::remove_var(key) }
    }
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn discovery_declarations_reject_unknown_values_and_collapse_locale_variants() {
    for field in [r#"languages = ["zz"]"#, r#"language_neutral = "yes""#] {
        assert!(parse_app_config(&format!("[app]\n{field}").parse().unwrap()).is_err());
    }
    let doc = "[app]\nlanguages = [\"PT-br\", \"pt\"]".parse().unwrap();
    assert_eq!(
        parse_app_config(&doc).unwrap().unwrap().languages,
        Some(vec!["pt".into()])
    );
}

#[test]
fn remix_only_app_must_allow_remixing() {
    let parse = |body: &str| parse_app_config(&format!("[app]\n{body}").parse().unwrap());
    assert!(parse("remix_only = true\nallow_remixing = false").is_err());
    assert!(parse("remix_only = \"yes\"").is_err());
    assert_eq!(
        parse("remix_only = false\nallow_remixing = false")
            .unwrap()
            .unwrap()
            .remix_only,
        Some(false)
    );
}
