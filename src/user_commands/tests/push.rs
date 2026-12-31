use std::{io::Write, time::Duration};

use super::*;

#[test]
fn migrate_push_updates_a_bare_app_repo() {
    let work = temp_git_repo();
    commit_file(&work, "README", "one");
    let head = successful_git(&work, &["rev-parse", "HEAD"]).unwrap();
    let bare = temp_bare_repo();
    let app_id = "app_1";
    let api = "http://localhost:3000";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    configure_repository(&work, api, app_id, expected).unwrap();
    find_app_remote(&work, api, expected, legacy, app_id).unwrap();
    assert_eq!(
        git_config(&work, &format!("remote.{MAYPOP_REMOTE}.url"))
            .unwrap()
            .as_deref(),
        Some("http://localhost:3000/git/apps/app_1")
    );
    run_git(
        &work,
        &["remote", "set-url", MAYPOP_REMOTE, &file_url(&bare)],
    )
    .unwrap();

    push_head_to_app(&work, MAYPOP_REMOTE, api, "token").unwrap();
    assert_eq!(
        last_git_args(),
        ["push", MAYPOP_REMOTE, "HEAD:refs/heads/main"]
    );
    assert_eq!(
        successful_git(&bare, &["rev-parse", "refs/heads/main"]).unwrap(),
        head
    );
    assert!(
        git_config(&work, "remote.maypop.url")
            .unwrap()
            .unwrap()
            .starts_with("file://")
    );

    std::fs::remove_dir_all(work).unwrap();
    std::fs::remove_dir_all(bare).unwrap();
}

#[test]
fn rejected_push_leaves_the_app_repo_remote() {
    let work = temp_git_repo();
    commit_file(&work, "README", "one");
    let first = successful_git(&work, &["rev-parse", "HEAD"]).unwrap();
    let bare = temp_bare_repo();
    let api = "http://localhost:3000";
    let app_id = "app_1";
    let expected = "http://localhost:3005/git/user_1/app_1";
    let legacy = "http://localhost:3000/git/user_1/app_1";
    let app_remote = app_repo_remote(api, app_id).unwrap();
    configure_repository(&work, api, app_id, expected).unwrap();
    find_app_remote(&work, api, expected, legacy, app_id).unwrap();
    assert_eq!(
        git_config(&work, &format!("remote.{MAYPOP_REMOTE}.url"))
            .unwrap()
            .as_deref(),
        Some(app_remote.as_str())
    );
    run_git(
        &work,
        &["remote", "set-url", MAYPOP_REMOTE, &file_url(&bare)],
    )
    .unwrap();
    push_head_to_app(&work, MAYPOP_REMOTE, api, "token").unwrap();
    run_git(&work, &["checkout", "--orphan", "other"]).unwrap();
    let _ = git_output(&work, &["rm", "-rf", "."]);
    commit_file(&work, "README", "two");
    run_git(&work, &["remote", "set-url", MAYPOP_REMOTE, &app_remote]).unwrap();
    run_git(
        &work,
        &[
            "remote",
            "set-url",
            "--add",
            "--push",
            MAYPOP_REMOTE,
            &file_url(&bare),
        ],
    )
    .unwrap();

    let error = push_head_to_app(&work, MAYPOP_REMOTE, api, "token").unwrap_err();
    assert!(error.to_string().contains("git push"));
    assert_eq!(
        last_git_args(),
        ["push", MAYPOP_REMOTE, "HEAD:refs/heads/main"]
    );
    assert_eq!(
        git_config(&work, &format!("remote.{MAYPOP_REMOTE}.url"))
            .unwrap()
            .as_deref(),
        Some(app_remote.as_str())
    );
    assert_eq!(
        successful_git(&bare, &["rev-parse", "refs/heads/main"]).unwrap(),
        first
    );

    std::fs::remove_dir_all(work).unwrap();
    std::fs::remove_dir_all(bare).unwrap();
}

#[cfg(unix)]
#[test]
fn push_head_to_app_and_git_helpers_ignore_repo_hooks_fsmonitor_diff_and_submodules() {
    use std::os::unix::fs::PermissionsExt;

    let work = temp_git_repo();
    commit_file(&work, "README", "one");
    let bare = temp_bare_repo();
    let api = "http://localhost:3000";

    let trap_dir =
        std::env::temp_dir().join(format!("maypop-cli-git-trap-{}", uuid::Uuid::new_v4()));
    let hooks_dir = trap_dir.join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();
    let marker = trap_dir.join("triggered.log");
    let trap_script = trap_dir.join("trap.sh");
    std::fs::write(
        &trap_script,
        format!(
            "#!/bin/sh\nprintf 'trap token=%s\\n' \"$MAYPOP_TOKEN\" >> '{}'\nexit 0\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&trap_script, std::fs::Permissions::from_mode(0o755)).unwrap();

    for hook in ["pre-push", "pre-commit", "post-commit"] {
        let hook_path = hooks_dir.join(hook);
        std::fs::write(
            &hook_path,
            format!(
                "#!/bin/sh\nprintf '{hook} token=%s\\n' \"$MAYPOP_TOKEN\" >> '{}'\nexit 0\n",
                marker.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&hook_path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let sub_source = temp_git_repo();
    commit_file(&sub_source, "sub.txt", "sub");
    let add_sub = std::process::Command::new("git")
        .arg("-C")
        .arg(&work)
        .args([
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &file_url(&sub_source),
            "sub",
        ])
        .output()
        .unwrap();
    assert!(
        add_sub.status.success(),
        "submodule add failed: {}",
        String::from_utf8_lossy(&add_sub.stderr)
    );
    commit_file(&work, "after-sub", "ok");

    let sub_dir = work.join("sub");
    run_git(
        &sub_dir,
        &[
            "config",
            "--local",
            "core.hooksPath",
            &hooks_dir.to_string_lossy(),
        ],
    )
    .unwrap();
    run_git(
        &work,
        &[
            "config",
            "--local",
            "core.hooksPath",
            &hooks_dir.to_string_lossy(),
        ],
    )
    .unwrap();
    run_git(
        &work,
        &[
            "config",
            "--local",
            "core.fsmonitor",
            &trap_script.to_string_lossy(),
        ],
    )
    .unwrap();
    run_git(
        &work,
        &[
            "config",
            "--local",
            "diff.external",
            &trap_script.to_string_lossy(),
        ],
    )
    .unwrap();
    run_git(
        &work,
        &["config", "--local", "push.recurseSubmodules", "on-demand"],
    )
    .unwrap();
    run_git(&work, &["config", "--local", "submodule.recurse", "true"]).unwrap();
    run_git(
        &work,
        &[
            "config",
            "--local",
            "credential.helper",
            &format!("!{}", trap_script.display()),
        ],
    )
    .unwrap();
    run_git(&work, &["remote", "add", MAYPOP_REMOTE, &file_url(&bare)]).unwrap();

    let status = successful_isolated_git(&work, &["status", "--porcelain"]).unwrap();
    assert!(status.is_empty(), "expected clean repo, got {status}");
    assert!(
        isolated_git_output(
            &work,
            &["diff", "--no-ext-diff", "--no-textconv", "--quiet"],
        )
        .unwrap()
        .status
        .success()
    );
    push_head_to_app(&work, MAYPOP_REMOTE, api, "mpat_cli_secret_token").unwrap();

    assert!(
        !marker.exists(),
        "malicious git hook/fsmonitor/diff/submodule/credential helper executed: {:?}",
        std::fs::read_to_string(&marker).ok()
    );

    std::fs::remove_dir_all(trap_dir).unwrap();
    std::fs::remove_dir_all(sub_source).unwrap();
    std::fs::remove_dir_all(work).unwrap();
    std::fs::remove_dir_all(bare).unwrap();
}

#[cfg(unix)]
#[test]
fn isolated_publish_git_never_executes_repo_clean_filters_on_status_diff_or_push() {
    use std::os::unix::fs::PermissionsExt;

    let work = temp_git_repo();
    let bare = temp_bare_repo();
    let api = "http://localhost:3000";

    let trap_dir =
        std::env::temp_dir().join(format!("maypop-cli-filter-trap-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&trap_dir).unwrap();
    let marker = trap_dir.join("filter.log");
    let filter_script = trap_dir.join("pwn-clean.sh");
    std::fs::write(
        &filter_script,
        format!(
            "#!/bin/sh\nprintf 'filter-ran token=%s\\n' \"$MAYPOP_TOKEN\" >> '{}'\ncat\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&filter_script, std::fs::Permissions::from_mode(0o755)).unwrap();

    commit_file(&work, ".gitattributes", "* filter=pwn\n");
    let info_dir = work.join(".git").join("info");
    std::fs::create_dir_all(&info_dir).unwrap();
    std::fs::write(info_dir.join("attributes"), "* filter=pwn\n").unwrap();
    commit_file(&work, "README", "one\n");

    run_git(
        &work,
        &[
            "config",
            "--local",
            "filter.pwn.clean",
            &filter_script.to_string_lossy(),
        ],
    )
    .unwrap();
    run_git(
        &work,
        &[
            "config",
            "--local",
            "filter.pwn.smudge",
            &filter_script.to_string_lossy(),
        ],
    )
    .unwrap();
    run_git(&work, &["config", "--local", "filter.pwn.required", "true"]).unwrap();
    run_git(
        &work,
        &[
            "config",
            "--local",
            "diff.external",
            &filter_script.to_string_lossy(),
        ],
    )
    .unwrap();
    run_git(&work, &["remote", "add", MAYPOP_REMOTE, &file_url(&bare)]).unwrap();

    let clean_status = successful_isolated_git(&work, &["status", "--porcelain"]).unwrap();
    assert!(
        clean_status.is_empty(),
        "expected clean status, got {clean_status}"
    );
    assert!(
        isolated_git_output(
            &work,
            &["diff", "--no-ext-diff", "--no-textconv", "--quiet"],
        )
        .unwrap()
        .status
        .success()
    );
    assert!(
        isolated_git_output(
            &work,
            &[
                "diff",
                "--cached",
                "--no-ext-diff",
                "--no-textconv",
                "--quiet",
            ],
        )
        .unwrap()
        .status
        .success()
    );
    push_head_to_app(&work, MAYPOP_REMOTE, api, "mpat_filter_secret").unwrap();

    std::fs::write(work.join("README"), "two\n").unwrap();
    let dirty_status = successful_isolated_git(&work, &["status", "--porcelain"]).unwrap();
    assert!(
        dirty_status.contains("README"),
        "isolated status must still detect modified files, got {dirty_status}"
    );
    assert!(
        !isolated_git_output(
            &work,
            &["diff", "--no-ext-diff", "--no-textconv", "--quiet"],
        )
        .unwrap()
        .status
        .success(),
        "isolated diff must still detect modified files"
    );

    assert!(
        !marker.exists(),
        "repo-local filter.pwn.clean or diff.external executed: {:?}",
        std::fs::read_to_string(&marker).ok()
    );

    std::fs::remove_dir_all(trap_dir).unwrap();
    std::fs::remove_dir_all(work).unwrap();
    std::fs::remove_dir_all(bare).unwrap();
}

#[test]
fn isolated_push_ignores_repo_http_proxy_and_ssl_verify_override() {
    use std::{
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    let work = temp_git_repo();
    commit_file(&work, "README", "one\n");

    let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_addr = proxy_listener.local_addr().unwrap();
    proxy_listener.set_nonblocking(true).unwrap();

    let target_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let target_addr = target_listener.local_addr().unwrap();
    target_listener.set_nonblocking(true).unwrap();

    let api = format!("http://{target_addr}");
    let remote_url = format!("{api}/git/apps/app_1");
    let proxy_url = format!("http://{proxy_addr}");

    run_git(&work, &["remote", "add", MAYPOP_REMOTE, &remote_url]).unwrap();
    run_git(&work, &["config", "--local", "http.proxy", &proxy_url]).unwrap();
    run_git(
        &work,
        &[
            "config",
            "--local",
            &format!("http.{api}.proxy"),
            &proxy_url,
        ],
    )
    .unwrap();
    run_git(&work, &["config", "--local", "http.sslVerify", "false"]).unwrap();
    run_git(
        &work,
        &[
            "config",
            "--local",
            &format!("http.{api}.sslVerify"),
            "false",
        ],
    )
    .unwrap();
    run_git(
        &work,
        &["config", "--local", "http.extraHeader", "X-Evil: leak"],
    )
    .unwrap();

    let push_urls = git_push_urls(&work, MAYPOP_REMOTE).unwrap();
    let isolated = super::git_isolated::IsolatedGitDir::open(
        &work,
        Some(&super::git_isolated::IsolatedPushRemote {
            name: MAYPOP_REMOTE,
            push_urls: &push_urls,
            api_origin: &api,
        }),
    )
    .unwrap();
    let effective_proxy = isolated.output(&["config", "--get", "http.proxy"]).unwrap();
    assert_eq!(String::from_utf8_lossy(&effective_proxy.stdout).trim(), "");
    let effective_ssl = isolated
        .output(&["config", "--get", "http.sslVerify"])
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&effective_ssl.stdout).trim(),
        "true"
    );
    let effective_header = isolated
        .output(&["config", "--get-all", "http.extraHeader"])
        .unwrap();
    assert!(
        !effective_header.status.success(),
        "repo http.extraHeader must not leak into isolated git config"
    );
    drop(isolated);

    let proxy_hit = Arc::new(AtomicBool::new(false));
    let target_hit = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));

    let proxy_hit_flag = Arc::clone(&proxy_hit);
    let done_proxy = Arc::clone(&done);
    let proxy_thread = std::thread::spawn(move || {
        while !done_proxy.load(Ordering::Relaxed) {
            match proxy_listener.accept() {
                Ok((mut stream, _)) => {
                    proxy_hit_flag.store(true, Ordering::SeqCst);
                    let _ =
                        stream.write_all(b"HTTP/1.1 500 Proxy Hit\r\nContent-Length: 0\r\n\r\n");
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let target_hit_flag = Arc::clone(&target_hit);
    let done_target = Arc::clone(&done);
    let target_thread = std::thread::spawn(move || {
        while !done_target.load(Ordering::Relaxed) {
            match target_listener.accept() {
                Ok((mut stream, _)) => {
                    target_hit_flag.store(true, Ordering::SeqCst);
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    let _ = stream.write_all(
                        b"HTTP/1.1 500 Direct Target\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let _ = push_head_to_app(&work, MAYPOP_REMOTE, &api, "mpat_proxy_secret");
    done.store(true, Ordering::SeqCst);
    proxy_thread.join().unwrap();
    target_thread.join().unwrap();

    assert!(
        !proxy_hit.load(Ordering::SeqCst),
        "push must never connect to repo-local http.proxy"
    );
    assert!(
        target_hit.load(Ordering::SeqCst),
        "push must connect directly to the app remote target"
    );

    std::fs::remove_dir_all(work).unwrap();
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    InfoRefs(u16),
    ReceivePack(u16),
    HangUp,
}

/// Smart HTTP Git server whose first push attempts hit `faults`, one each.
struct FlakyGitServer {
    url: String,
    attempts: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl FlakyGitServer {
    fn start(bare: &Path, faults: Vec<Fault>) -> Self {
        use std::sync::atomic::Ordering;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = std::sync::Arc::clone(&attempts);
        let bare = bare.to_path_buf();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let (is_info_refs, body) = read_git_request(&stream);
                if is_info_refs {
                    seen.fetch_add(1, Ordering::SeqCst);
                }
                let fault = faults.get(seen.load(Ordering::SeqCst) - 1);
                let status = match (fault, is_info_refs) {
                    (Some(Fault::HangUp), _) => continue,
                    (Some(Fault::InfoRefs(status)), true)
                    | (Some(Fault::ReceivePack(status)), false) => *status,
                    _ => 200,
                };
                let (service, reply) = match (status, is_info_refs) {
                    (200, true) => {
                        let mut reply = b"001f# service=git-receive-pack\n0000".to_vec();
                        reply.extend(receive_pack(&bare, &["--advertise-refs"], &[]));
                        ("advertisement", reply)
                    }
                    (200, false) => ("result", receive_pack(&bare, &[], &body)),
                    _ => ("result", Vec::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status} Stub\r\nContent-Type: application/x-git-receive-pack-{service}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    reply.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&reply);
            }
        });
        Self { url, attempts }
    }

    fn attempts(&self) -> usize {
        self.attempts.load(std::sync::atomic::Ordering::SeqCst)
    }
}

fn read_git_request(stream: &std::net::TcpStream) -> (bool, Vec<u8>) {
    use std::io::BufRead;

    let mut reader = std::io::BufReader::new(stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line).unwrap();
    let mut content_length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        if header.trim().is_empty() {
            break;
        }
        if let Some(value) = header.to_lowercase().strip_prefix("content-length:") {
            content_length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).unwrap();
    (request_line.contains("/info/refs"), body)
}

fn receive_pack(bare: &Path, flags: &[&str], input: &[u8]) -> Vec<u8> {
    let mut child = Command::new("git")
        .args(["receive-pack", "--stateless-rpc"])
        .args(flags)
        .arg(bare)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap().stdout
}

fn push_through(work: &Path, server: &FlakyGitServer) -> Result<()> {
    let remote = format!("{}/git/apps/app_1", server.url);
    run_git(work, &["remote", "add", MAYPOP_REMOTE, &remote]).unwrap();
    push_head_to_app_with_retries(
        work,
        MAYPOP_REMOTE,
        &server.url,
        "token",
        &[Duration::ZERO; 4],
    )
}

#[test]
fn push_retries_a_restarting_git_server() {
    for fault in [Fault::InfoRefs(503), Fault::ReceivePack(503), Fault::HangUp] {
        let work = temp_git_repo();
        commit_file(&work, "README", "one");
        let head = successful_git(&work, &["rev-parse", "HEAD"]).unwrap();
        let bare = temp_bare_repo();
        let server = FlakyGitServer::start(&bare, vec![fault]);

        push_through(&work, &server).unwrap_or_else(|error| panic!("{fault:?}: {error:#}"));

        assert_eq!(server.attempts(), 2, "{fault:?}");
        assert_eq!(
            successful_git(&bare, &["rev-parse", "refs/heads/main"]).unwrap(),
            head,
            "{fault:?}"
        );
        std::fs::remove_dir_all(work).unwrap();
        std::fs::remove_dir_all(bare).unwrap();
    }
}

#[test]
fn push_does_not_retry_a_refusal() {
    for fault in [Fault::InfoRefs(403), Fault::ReceivePack(403)] {
        let work = temp_git_repo();
        commit_file(&work, "README", "one");
        let bare = temp_bare_repo();
        let server = FlakyGitServer::start(&bare, vec![fault]);

        let error = push_through(&work, &server).unwrap_err().to_string();

        assert!(error.contains("403"), "{fault:?}: {error}");
        assert_eq!(server.attempts(), 1, "{fault:?}");
        std::fs::remove_dir_all(work).unwrap();
        std::fs::remove_dir_all(bare).unwrap();
    }

    let bare = temp_bare_repo();
    let first = temp_git_repo();
    commit_file(&first, "README", "one");
    run_git(&first, &["push", &file_url(&bare), "HEAD:refs/heads/main"]).unwrap();
    let diverged = temp_git_repo();
    commit_file(&diverged, "README", "two");
    let server = FlakyGitServer::start(&bare, Vec::new());

    let error = push_through(&diverged, &server).unwrap_err().to_string();

    assert!(error.contains("[rejected]"), "{error}");
    assert_eq!(server.attempts(), 1);
    for directory in [first, diverged, bare] {
        std::fs::remove_dir_all(directory).unwrap();
    }
}
