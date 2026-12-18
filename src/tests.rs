use clap::{CommandFactory, Parser};

use super::*;

#[test]
fn default_binary_exposes_only_the_product_workflows() {
    let command = Cli::command();
    assert_eq!(command.get_version(), Some(env!("CARGO_PKG_VERSION")));
    let visible = command
        .get_subcommands()
        .filter(|subcommand| !subcommand.is_hide_set())
        .map(|subcommand| subcommand.get_name())
        .filter(|name| *name != "help")
        .collect::<Vec<_>>();

    #[cfg(not(feature = "admin"))]
    assert_eq!(
        visible,
        [
            "auth",
            "init",
            "reference",
            "dev",
            "functions",
            "publish",
            "migrate",
            "info",
            "app",
            "data",
            "products",
            "status",
            "ai",
            "mcp",
            "profile"
        ]
    );
    #[cfg(feature = "admin")]
    for required in [
        "auth",
        "init",
        "reference",
        "dev",
        "functions",
        "publish",
        "migrate",
        "info",
        "app",
        "data",
        "products",
        "status",
        "ai",
        "mcp",
        "profile",
    ] {
        assert!(visible.contains(&required));
    }
}

#[test]
fn data_kv_rm_refuses_prefix_deletes() {
    assert!(
        Cli::try_parse_from(["maypop", "data", "kv", "rm", "--prefix", "notes/", "theme"]).is_err()
    );
}

#[test]
fn sandbox_build_is_off_unless_the_hidden_flag_is_set() {
    let off = Cli::try_parse_from(["maypop", "publish"]).unwrap();
    assert!(matches!(
        off.command,
        Commands::Publish {
            sandbox_build: false,
            changelog: None,
        }
    ));
    let on = Cli::try_parse_from(["maypop", "publish", "--sandbox-build"]).unwrap();
    assert!(matches!(
        on.command,
        Commands::Publish {
            sandbox_build: true,
            changelog: None,
        }
    ));
}
