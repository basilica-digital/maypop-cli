use std::sync::Mutex;

use super::*;
use crate::credentials::{self, Credentials};

static CREDENTIAL_CONFIG: Mutex<()> = Mutex::new(());

fn temp_git_repo() -> PathBuf {
    let directory = std::env::temp_dir().join(format!("maypop-cli-git-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    run_git(&directory, &["init", "-b", "main"]).unwrap();
    directory
}

fn origin_urls(directory: &Path) -> (String, String) {
    (
        successful_git(directory, &["remote", "get-url", MAYPOP_REMOTE]).unwrap(),
        successful_git(directory, &["remote", "get-url", "--push", MAYPOP_REMOTE]).unwrap(),
    )
}

fn assert_rejected_origin(directory: &Path, api: &str, expected: &str, legacy: &str, app_id: &str) {
    let before = origin_urls(directory);
    let error = find_app_remote(directory, api, expected, legacy, app_id).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("no Git remote points at this Maypop app")
    );
    assert_eq!(origin_urls(directory), before);
}

fn last_git_args() -> Vec<String> {
    LAST_GIT_ARGS.with(|cell| cell.borrow().clone())
}

fn commit_file(repository: &Path, name: &str, contents: &str) {
    std::fs::write(repository.join(name), contents).unwrap();
    run_git(repository, &["add", name]).unwrap();
    run_git(
        repository,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-m",
            name,
        ],
    )
    .unwrap();
}

fn temp_bare_repo() -> PathBuf {
    let directory = std::env::temp_dir().join(format!("maypop-cli-bare-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    run_git(&directory, &["init", "--bare", "-b", "main"]).unwrap();
    directory
}

fn file_url(path: &Path) -> String {
    format!("file://{}", path.display())
}

fn example_login(api_url: &str, token: &str, git_user_id: &str) -> Credentials {
    Credentials {
        api_url: api_url.into(),
        token: token.into(),
        expires_at: "2099-01-01T00:00:00Z".into(),
        user: CredentialUser {
            id: git_user_id.into(),
            username: git_user_id.into(),
            name: None,
            email: format!("{git_user_id}@example.com"),
            git_user_id: git_user_id.into(),
            git_server_url: format!("{api_url}/git"),
        },
    }
}

fn with_saved_profiles<T>(run: impl FnOnce() -> T) -> T {
    let _guard = CREDENTIAL_CONFIG.lock().unwrap();
    let directory =
        std::env::temp_dir().join(format!("maypop-cli-config-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    std::env::set_var("MAYPOP_CONFIG_DIR", &directory);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    std::env::remove_var("MAYPOP_CONFIG_DIR");
    let _ = std::fs::remove_dir_all(directory);
    result.unwrap()
}

mod credential_scope;
mod metadata;
mod push;
mod remote_repair;
mod remote_validation;
