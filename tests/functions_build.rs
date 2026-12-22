use std::{fs, process::Command};

#[test]
fn build_diagnoses_bad_manifests_before_compiling() {
    let dir = tempfile::tempdir().unwrap();
    for (field, invalid) in [
        ("access", "access='members'"),
        ("roles", "roles=['owner']"),
        ("schedule", "schedule='@daily'"),
        ("mcp", "mcp=false"),
        ("secrets", "secrets=[]"),
        ("origins", "origins=[]"),
        ("unknown", "unknown=true"),
        ("cost", "cost=101"),
        ("feed", "feed='yes'"),
        ("quota_scope", "quota_scope='owner'"),
        ("triggers", "triggers=[{on_kv_change=''}]"),
        (
            "input_schema",
            "input_schema={type='object',properties={x={type='integerish'}}}",
        ),
    ] {
        fs::write(
            dir.path().join("maypop.toml"),
            format!("[functions.score]\nsource='score.ts'\n{invalid}"),
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_maypop"))
            .current_dir(dir.path())
            .args(["functions", "build"])
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && error.contains("functions.score") && error.contains(field),
            "{error}"
        );
    }
}

#[test]
fn shared_compiler_builds_a_guest_in_an_app_without_node_modules() {
    let sdk = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sdk");
    if !sdk.join("node_modules/.bin/esbuild").is_file() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("maypop.toml"),
        "[functions.score]\nsource='score.ts'",
    )
    .unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_maypop"))
            .env("MAYPOP_FUNCTIONS_TOOLCHAIN_DIR", &sdk)
            .current_dir(root)
            .args(["functions", "build"])
            .output()
            .unwrap()
    };
    fs::write(root.join("score.ts"), "export default (").unwrap();
    let bad = run();
    assert!(!bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("score.ts"));
    fs::write(root.join("score.ts"), "import { accept, kv } from 'maypop-functions'; export default () => accept(kv.count('scores/'));").unwrap();
    let good = run();
    assert!(
        good.status.success(),
        "{}",
        String::from_utf8_lossy(&good.stderr)
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join(".maypop/functions/manifest.json")).unwrap())
            .unwrap();
    let bundle = fs::metadata(
        root.join(".maypop/functions")
            .join(manifest["revision"].as_str().unwrap())
            .join("score/bundle.js"),
    )
    .unwrap();
    assert!((1..512 * 1024).contains(&bundle.len()));
    assert!(!root.join(".maypop/functions/score.wasm").exists());
    assert!(!root.join("node_modules").exists());
}

#[test]
fn a_feed_function_built_offline_posts_through_the_feed_interface() {
    let sdk = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sdk");
    let has_node = Command::new("node").arg("--version").output().is_ok();
    if !sdk.join("node_modules/.bin/esbuild").is_file() || !has_node {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("maypop.toml"),
        "[functions.daily]\nsource='daily.ts'\nfeed=true",
    )
    .unwrap();
    fs::write(
        root.join("daily.ts"),
        "import { accept, feed } from '@basilica-digital/maypop-sdk/functions'; \
         export default () => accept(feed.post({ key: 'daily', title: 'Today' }));",
    )
    .unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_maypop"))
        .env("MAYPOP_FUNCTIONS_TOOLCHAIN_DIR", &sdk)
        .current_dir(root)
        .args(["functions", "build"])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join(".maypop/functions/manifest.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["functions"]["daily"]["feed"], true);
    let worker = root
        .join(".maypop/functions")
        .join(manifest["revision"].as_str().unwrap())
        .join("daily/worker.mjs");
    let host = r#"
        import { Worker } from "node:worker_threads";
        const buffer = new SharedArrayBuffer(1 << 16);
        const size = new Int32Array(buffer, 0, 1);
        const calls = [];
        const worker = new Worker(process.argv.at(-1), { workerData: { input: {}, buffer }, execArgv: [] });
        worker.on("error", (error) => { console.error(error); process.exit(1); });
        worker.on("message", (message) => {
          if ("result" in message) {
            console.log(JSON.stringify({ calls, result: JSON.parse(message.result) }));
            void worker.terminate();
            return;
          }
          calls.push([message.op, JSON.parse(message.args)]);
          const written = Buffer.from(buffer, 4).write('{"id":"card-1","replaced":false}');
          Atomics.store(size, 0, written);
          Atomics.notify(size, 0);
        });
    "#;
    let run = Command::new("node")
        .args(["--input-type=module", "--eval", host])
        .arg(&worker)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let seen: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(
        seen["calls"],
        serde_json::json!([["feed-post", {"key": "daily", "title": "Today"}]])
    );
    assert_eq!(seen["result"]["data"]["id"], "card-1");
}

#[cfg(unix)]
#[test]
fn builds_strip_credentials_and_failed_rebuilds_keep_the_last_revision() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bin = root.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    let compiler = bin.join("esbuild");
    fs::write(
        &compiler,
        r#"#!/bin/sh
if env | grep -Eq '^MAYPOP_(EVE_|TOKEN=|TOKEN_FD=|BRIDGE_TOKEN=)'; then exit 1; fi
out=""
meta=""
for arg in "$@"; do
  case "$arg" in
    --outfile=*) out="${arg#--outfile=}" ;;
    --metafile=*) meta="${arg#--metafile=}" ;;
  esac
done
printf '() => 42\n' > "$out"
printf '{"inputs":{"score.ts":{}}}\n' > "$meta"
"#,
    )
    .unwrap();
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(root.join("score.ts"), "export default () => 42").unwrap();
    fs::write(
        root.join("maypop.toml"),
        "[functions.score]\nsource='score.ts'",
    )
    .unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_maypop"))
            .current_dir(root)
            .args(["functions", "build"])
            .env("MAYPOP_FUNCTIONS_TOOLCHAIN_DIR", root)
            .env("MAYPOP_TOKEN", "secret")
            .env("MAYPOP_TOKEN_FD", "4")
            .env("MAYPOP_BRIDGE_TOKEN", "secret")
            .env("MAYPOP_EVE_FUTURE", "secret")
            .output()
            .unwrap()
    };
    let out = run();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let manifest = root.join(".maypop/functions/manifest.json");
    let previous = fs::read(&manifest).unwrap();
    fs::write(&compiler, "#!/bin/sh\nexit 1").unwrap();
    assert!(!run().status.success());
    assert_eq!(fs::read(manifest).unwrap(), previous);
}

#[cfg(unix)]
#[test]
fn source_and_schema_symlinks_cannot_read_outside_the_repository() {
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    for file in ["schema.json", "check.wasm"] {
        std::os::unix::fs::symlink(external.path().join(file), root.path().join(file)).unwrap();
    }
    fs::write(external.path().join("check.wasm"), b"\0asm\x0d\0\x01\0").unwrap();
    fs::write(external.path().join("schema.json"), r#"{"type":"object"}"#).unwrap();
    fs::write(root.path().join("inside.wasm"), b"\0asm\x0d\0\x01\0").unwrap();
    for fields in [
        "source='check.wasm'",
        "source='inside.wasm'\ninput_schema='schema.json'",
    ] {
        fs::write(
            root.path().join("maypop.toml"),
            format!("[functions.check]\n{fields}"),
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_maypop"))
            .current_dir(root.path())
            .args(["functions", "bundle"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("outside repository"));
    }
}

#[cfg(unix)]
#[test]
fn transitive_imports_outside_the_repository_are_rejected() {
    let sdk = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sdk");
    if !sdk.join("node_modules/.bin/esbuild").is_file() {
        return;
    }
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("app");
    let external = parent.path().join("external");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&external).unwrap();
    fs::write(external.join("secret.json"), r#"{"token":"leaked"}"#).unwrap();
    fs::write(
        external.join("secret.js"),
        "export const secret = 'leaked';\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(external.join("secret.js"), root.join("linked.js")).unwrap();
    fs::write(root.join("helper.ts"), "export const value = 7;\n").unwrap();
    fs::write(
        root.join("maypop.toml"),
        "[functions.score]\nsource='score.ts'\n",
    )
    .unwrap();

    let run = |source: &str| {
        fs::write(root.join("score.ts"), source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_maypop"))
            .env("MAYPOP_FUNCTIONS_TOOLCHAIN_DIR", &sdk)
            .current_dir(&root)
            .args(["functions", "bundle"])
            .output()
            .unwrap()
    };

    let abs_secret = external.join("secret.json");
    for malicious in [
        "import s from '../external/secret.json'; export default () => s;",
        &format!(
            "import s from {}; export default () => s;",
            serde_json::to_string(&abs_secret).unwrap()
        ),
        "import { secret } from './linked.js'; export default () => secret;",
    ] {
        let out = run(malicious);
        assert!(
            !out.status.success(),
            "expected escape rejection for {malicious}"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("outside repository"), "{stderr}");
    }

    let ok = run("import { value } from './helper'; export default () => value;");
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
}

#[cfg(unix)]
#[test]
fn monorepo_hoisted_imports_are_allowed_locally_but_rejected_in_sandbox() {
    let sdk = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sdk");
    if !sdk.join("node_modules/.bin/esbuild").is_file() {
        return;
    }
    let workspace = tempfile::tempdir().unwrap();
    fs::create_dir_all(workspace.path().join(".git")).unwrap();
    fs::create_dir_all(workspace.path().join("node_modules/shared-pkg")).unwrap();
    fs::write(
        workspace
            .path()
            .join("node_modules/shared-pkg/package.json"),
        r#"{"name":"shared-pkg","main":"index.js"}"#,
    )
    .unwrap();
    fs::write(
        workspace.path().join("node_modules/shared-pkg/index.js"),
        "export const answer = 42;\n",
    )
    .unwrap();
    let app = workspace.path().join("apps/demo");
    fs::create_dir_all(&app).unwrap();
    fs::write(
        app.join("maypop.toml"),
        "[functions.score]\nsource='score.ts'\n",
    )
    .unwrap();
    fs::write(
        app.join("score.ts"),
        "import { answer } from 'shared-pkg'; export default () => answer;\n",
    )
    .unwrap();

    let local = Command::new(env!("CARGO_BIN_EXE_maypop"))
        .env("MAYPOP_FUNCTIONS_TOOLCHAIN_DIR", &sdk)
        .env_remove("MAYPOP_AGENT_SANDBOX_INNER")
        .current_dir(&app)
        .args(["functions", "bundle"])
        .output()
        .unwrap();
    assert!(
        local.status.success(),
        "{}",
        String::from_utf8_lossy(&local.stderr)
    );

    let sandboxed = Command::new(env!("CARGO_BIN_EXE_maypop"))
        .env("MAYPOP_FUNCTIONS_TOOLCHAIN_DIR", &sdk)
        .env("MAYPOP_AGENT_SANDBOX_INNER", "1")
        .current_dir(&app)
        .args(["functions", "bundle"])
        .output()
        .unwrap();
    assert!(!sandboxed.status.success());
    let stderr = String::from_utf8_lossy(&sandboxed.stderr);
    assert!(stderr.contains("outside repository"), "{stderr}");
}

#[cfg(unix)]
#[test]
fn pinned_toolchain_and_sandbox_do_not_fall_back_to_app_local_esbuild() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let empty_toolchain = tempfile::tempdir().unwrap();
    let bin = root.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    let marker = root.join("app-esbuild-ran");
    let compiler = bin.join("esbuild");
    fs::write(
        &compiler,
        format!(
            r#"#!/bin/sh
touch {}
out=""
meta=""
for arg in "$@"; do
  case "$arg" in
    --outfile=*) out="${{arg#--outfile=}}" ;;
    --metafile=*) meta="${{arg#--metafile=}}" ;;
  esac
done
printf '() => 1\n' > "$out"
printf '{{"inputs":{{"score.ts":{{}}}}}}\n' > "$meta"
"#,
            marker.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(root.join("score.ts"), "export default () => 1;\n").unwrap();
    fs::write(
        root.join("maypop.toml"),
        "[functions.score]\nsource='score.ts'\n",
    )
    .unwrap();

    let pinned_missing = Command::new(env!("CARGO_BIN_EXE_maypop"))
        .current_dir(root)
        .env("MAYPOP_FUNCTIONS_TOOLCHAIN_DIR", empty_toolchain.path())
        .env_remove("MAYPOP_AGENT_SANDBOX_INNER")
        .args(["functions", "bundle"])
        .output()
        .unwrap();
    assert!(!pinned_missing.status.success());
    assert!(
        !marker.exists(),
        "app-local esbuild must not run when toolchain is pinned"
    );

    let sandbox_inner = Command::new(env!("CARGO_BIN_EXE_maypop"))
        .current_dir(root)
        .env_remove("MAYPOP_FUNCTIONS_TOOLCHAIN_DIR")
        .env("MAYPOP_AGENT_SANDBOX_INNER", "1")
        .args(["functions", "bundle"])
        .output()
        .unwrap();
    assert!(
        !marker.exists(),
        "app-local esbuild must not run inside sandbox"
    );
    if !std::path::Path::new("/opt/maypop/functions-toolchain/node_modules/.bin/esbuild").is_file()
    {
        assert!(!sandbox_inner.status.success());

        let local_dev = Command::new(env!("CARGO_BIN_EXE_maypop"))
            .current_dir(root)
            .env_remove("MAYPOP_FUNCTIONS_TOOLCHAIN_DIR")
            .env_remove("MAYPOP_AGENT_SANDBOX_INNER")
            .args(["functions", "bundle"])
            .output()
            .unwrap();
        assert!(
            local_dev.status.success(),
            "{}",
            String::from_utf8_lossy(&local_dev.stderr)
        );
        assert!(
            marker.exists(),
            "unsandboxed local dev should still use app-local esbuild"
        );
    }
}
