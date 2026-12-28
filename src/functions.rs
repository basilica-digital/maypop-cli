use std::{fs, io::Read, path::Path};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::{
    app_session::Session,
    user_commands::{successful_json, successful_json_for},
};

#[derive(clap::Subcommand)]
pub(crate) enum Command {
    Build,
    #[command(hide = true)]
    Bundle,
    Deploy,
    List,
    Invoke {
        name: String,
        #[arg(long, default_value = "{}")]
        input: String,
        /// Use the standalone dev host on loopback without signing in
        #[arg(long)]
        local: bool,
        #[arg(long, requires = "local", default_value_t = 5173)]
        port: u16,
    },
    Status {
        execution_id: uuid::Uuid,
    },
    Logs {
        name: Option<String>,
    },
    Stats {
        #[arg(long)]
        function: Option<String>,
        #[arg(long)]
        user: Option<uuid::Uuid>,
        #[arg(long)]
        days: Option<u32>,
    },
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        (1..=64).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        "invalid function name {name}"
    );
    Ok(())
}

fn tool(root: &Path, name: &str, strict: bool) -> Result<std::process::Command> {
    let toolchain = crate::credentials::functions_toolchain();
    let (path, cwd) = if strict || toolchain.is_some() {
        let trusted = toolchain
            .as_deref()
            .unwrap_or_else(|| Path::new("/opt/maypop/functions-toolchain"));
        if name == "node" {
            ensure!(
                trusted
                    .join("node_modules/@bytecodealliance/jco-transpile")
                    .is_dir(),
                "pinned functions toolchain is missing @bytecodealliance/jco-transpile"
            );
            let bin = trusted.join("node_modules/.bin").join(name);
            let path = if bin.is_file() { bin } else { name.into() };
            (path, trusted)
        } else {
            let bin = trusted.join("node_modules/.bin").join(name);
            ensure!(
                bin.is_file(),
                "pinned functions toolchain is missing {name}"
            );
            (bin, root)
        }
    } else {
        let dirs = [Path::new("/opt/maypop/functions-toolchain"), root];
        let path = dirs
            .into_iter()
            .map(|dir| dir.join("node_modules/.bin").join(name))
            .find(|path| path.is_file())
            .unwrap_or_else(|| name.into());
        let cwd = if name == "node" {
            dirs.into_iter()
                .find(|dir| {
                    dir.join("node_modules/@bytecodealliance/jco-transpile")
                        .is_dir()
                })
                .unwrap_or(root)
        } else {
            root
        };
        (path, cwd)
    };
    let mut command = std::process::Command::new(path);
    crate::credentials::strip_credentials(&mut command);
    command
        .current_dir(cwd)
        .stdout(std::process::Stdio::piped());
    Ok(command)
}

fn is_workspace_root(dir: &Path) -> bool {
    if dir.join(".git").exists() || dir.join("pnpm-workspace.yaml").is_file() {
        return true;
    }
    let pkg = dir.join("package.json");
    if pkg.is_file() {
        if let Ok(raw) = fs::read(&pkg) {
            if let Ok(value) = serde_json::from_slice::<Value>(&raw) {
                if value.get("workspaces").is_some() {
                    return true;
                }
            }
        }
    }
    false
}

fn allowed_import_root(canonical_root: &Path, strict: bool) -> std::path::PathBuf {
    if strict {
        return canonical_root.to_path_buf();
    }
    for ancestor in canonical_root.ancestors() {
        if is_workspace_root(ancestor) {
            return ancestor.to_path_buf();
        }
    }
    canonical_root.to_path_buf()
}

fn verify_metafile_inputs(
    name: &str,
    root: &Path,
    allowed_root: &Path,
    allowed_shims: &[&Path],
    meta_file: &Path,
) -> Result<()> {
    let raw = fs::read(meta_file)
        .with_context(|| format!("functions.{name}: missing esbuild metafile"))?;
    let meta: Value = serde_json::from_slice(&raw)
        .with_context(|| format!("functions.{name}: invalid esbuild metafile"))?;
    let inputs = meta
        .get("inputs")
        .and_then(Value::as_object)
        .with_context(|| format!("functions.{name}: esbuild metafile missing inputs"))?;
    for input in inputs.keys() {
        let resolved = root
            .join(input)
            .canonicalize()
            .with_context(|| format!("functions.{name}: cannot resolve import {input:?}"))?;
        let inside_root = resolved.starts_with(allowed_root);
        let is_shim = allowed_shims.iter().any(|shim| resolved == *shim);
        ensure!(
            inside_root || is_shim,
            "functions.{name}: import {input:?} resolves outside repository"
        );
    }
    Ok(())
}

pub(crate) fn print_bundle() -> Result<()> {
    serde_json::to_writer(std::io::stdout(), &build(&std::env::current_dir()?, false)?)?;
    Ok(())
}

pub(crate) fn build(root: &Path, sandbox: bool) -> Result<Option<Value>> {
    let path = root.join("maypop.toml");
    if !path.exists() {
        return Ok(None);
    }
    let config: Value = toml::from_str(&fs::read_to_string(confined(root, &path)?)?)?;
    let Some(functions) = config.get("functions") else {
        return Ok(None);
    };
    if sandbox {
        let output = crate::project::sandboxed_build(
            "/usr/local/bin/maypop",
            &["functions".into(), "bundle".into()],
            root,
            true,
            crate::project::BuildNetwork::Isolated,
        )?
        .stderr(std::process::Stdio::inherit())
        .output()?;
        ensure!(output.status.success(), "sandbox function build failed");
        return Ok(Some(serde_json::from_slice(&output.stdout)?));
    }
    let strict = crate::credentials::is_sandbox_inner();
    let canonical_root = root.canonicalize()?;
    let allowed_root = allowed_import_root(&canonical_root, strict);
    let dir = tempfile::tempdir()?;
    let guest = dir.path().join("guest.ts");
    let host = dir.path().join("host.js");
    fs::write(&guest, include_str!("guest.ts"))?;
    fs::write(&host, "export const call = globalThis.__maypopCall;")?;
    let feed = dir.path().join("feed.js");
    fs::write(&feed, "export const call = globalThis.__maypopFeedCall;")?;
    let canonical_guest = guest.canonicalize()?;
    let canonical_host = host.canonicalize()?;
    let canonical_feed = feed.canonicalize()?;
    let mut bundle = serde_json::Map::new();
    let functions = functions.as_object().context("expected [functions.name]")?;
    ensure!(functions.len() <= 16, "declare at most 16 functions");
    for (name, def) in functions {
        validate_name(name)?;
        let config = config_for_deploy(root, def).with_context(|| format!("functions.{name}"))?;
        let source = confined(
            root,
            &root.join(def["source"].as_str().context("function source required")?),
        )
        .with_context(|| format!("functions.{name}: cannot read source"))?;
        let entry = match source.extension().and_then(|ext| ext.to_str()) {
            Some("wasm") => {
                let file = fs::File::open(source)?;
                let metadata = file.metadata()?;
                ensure!(
                    metadata.is_file() && metadata.len() <= 24 << 20,
                    "functions.{name}: expected a WASM component up to 24 MiB"
                );
                let mut bytes = Vec::with_capacity(metadata.len() as usize);
                file.take((24 << 20) + 1).read_to_end(&mut bytes)?;
                ensure!(
                    bytes.len() <= 24 << 20 && wasmparser::Parser::is_component(&bytes),
                    "functions.{name}: expected a WASM component up to 24 MiB"
                );
                wasmparser::Validator::new()
                    .validate_all(&bytes)
                    .with_context(|| format!("functions.{name}: invalid WASM"))?;
                json!({"config":config,"wasm":STANDARD.encode(bytes)})
            }
            Some("ts" | "js" | "mjs") => {
                let entry = dir.path().join(format!("{name}.main.js"));
                let out_file = dir.path().join(format!("{name}.out.js"));
                let meta_file = dir.path().join(format!("{name}.meta.json"));
                fs::write(
                    &entry,
                    format!(
                        "import run from {}; export default run;",
                        serde_json::to_string(&source)?
                    ),
                )?;
                let canonical_entry = entry.canonicalize()?;
                let output = tool(root, "esbuild", strict)?
                    .arg(&entry)
                    .args([
                        "--bundle",
                        "--platform=neutral",
                        "--target=es2023",
                        "--format=iife",
                        "--minify",
                        "--global-name=guest",
                        "--footer:js=guest.default;",
                    ])
                    .arg(format!("--outfile={}", out_file.display()))
                    .arg(format!("--metafile={}", meta_file.display()))
                    .arg(format!(
                        "--alias:@basilica-digital/maypop-sdk/functions={}",
                        guest.display()
                    ))
                    .arg(format!("--alias:maypop-functions={}", guest.display()))
                    .arg(format!("--alias:maypop:baas/host@0.1.0={}", host.display()))
                    .arg(format!("--alias:maypop:baas/feed@0.1.0={}", feed.display()))
                    .stderr(std::process::Stdio::inherit())
                    .output()
                    .context("install esbuild or set MAYPOP_FUNCTIONS_TOOLCHAIN_DIR")?;
                ensure!(
                    output.status.success(),
                    "functions.{name}: guest bundle failed"
                );
                verify_metafile_inputs(
                    name,
                    root,
                    &allowed_root,
                    &[
                        &canonical_entry,
                        &canonical_guest,
                        &canonical_host,
                        &canonical_feed,
                    ],
                    &meta_file,
                )?;
                let mut bytes = Vec::new();
                fs::File::open(&out_file)
                    .with_context(|| format!("functions.{name}: missing bundle output"))?
                    .take((512 << 10) + 1)
                    .read_to_end(&mut bytes)?;
                ensure!(
                    bytes.len() <= 512 << 10,
                    "functions.{name}: JS exceeds 512 KiB"
                );
                let js = String::from_utf8(bytes)?;
                ensure!(
                    !js.trim().is_empty() && !js.contains('\0'),
                    "functions.{name}: invalid JS output"
                );
                json!({"config":config,"js":js})
            }
            _ => anyhow::bail!("functions.{name}: expected .ts, .js, .mjs or .wasm"),
        };
        bundle.insert(name.clone(), entry);
    }
    Ok(Some(Value::Object(bundle)))
}

fn config_for_deploy(root: &Path, def: &Value) -> Result<Value> {
    let mut config = def.clone();
    if let Some(Value::String(schema)) = def.get("input_schema") {
        let text = if schema.trim_start().starts_with('{') {
            schema.clone()
        } else {
            let path =
                confined(root, &root.join(schema)).context("cannot read input_schema file")?;
            fs::read_to_string(path)?
        };
        config["input_schema"] =
            serde_json::from_str(&text).context("input_schema is not valid JSON")?;
    }
    if let Some(schema) = config.get("input_schema") {
        ensure!(
            schema["type"] == "object" && schema.to_string().len() <= 16384,
            "input_schema must describe an object within 16 KiB"
        );
        jsonschema::validator_for(schema)
            .map_err(|e| anyhow::anyhow!("invalid input_schema: {e}"))?;
    }
    let manifest: Value = serde_json::from_str(include_str!("function-manifest.json"))?;
    jsonschema::validator_for(&manifest)?
        .validate(&config)
        .map_err(|error| anyhow::anyhow!("invalid manifest at {}: {error}", error.instance_path))?;
    let fields = config.as_object_mut().context("expected function table")?;
    fields.remove("source");
    fields.entry("access").or_insert(json!("none"));
    fields.entry("elevated").or_insert(json!(false));
    for (key, max) in [("title", 80), ("description", 1024)] {
        if let Some(text) = config[key].as_str() {
            ensure!(text.len() <= max && !text.contains('\0'), "invalid {key}");
        }
    }
    Ok(config)
}

fn confined(root: &Path, path: &Path) -> Result<std::path::PathBuf> {
    let path = path.canonicalize()?;
    ensure!(
        path.starts_with(root.canonicalize()?),
        "path outside repository"
    );
    Ok(path)
}

pub(crate) fn build_local(required: bool) -> Result<()> {
    let root = std::env::current_dir()?;
    let Some(bundle) = build(&root, false)? else {
        ensure!(!required, "missing [functions]");
        if root.join(".maypop/functions/manifest.json").exists() {
            fs::remove_file(
                confined(&root, &root.join(".maypop/functions"))?.join("manifest.json"),
            )?;
        }
        return Ok(());
    };
    let out = root.join(".maypop/functions");
    for path in [root.join(".maypop"), out.clone(), out.join(".gitignore")] {
        ensure!(!path.is_symlink(), "unexpected symlink {}", path.display());
    }
    fs::create_dir_all(&out)?;
    fs::write(out.join(".gitignore"), "*\n")?;
    let revision = uuid::Uuid::new_v4().to_string();
    let mut configs = serde_json::Map::new();
    for (name, entry) in bundle.as_object().unwrap() {
        let runtime = out.join(&revision).join(name);
        fs::create_dir_all(&runtime)?;
        if let Some(js) = entry["js"].as_str() {
            fs::write(runtime.join("bundle.js"), js)?;
            let engine = out.join(&revision).join("quickjs.wasm");
            if !engine.exists() {
                let bytes = include_bytes!(
                    "quickjs.wasm"
                );
                let core = wasmparser::Parser::new(0)
                    .parse_all(bytes)
                    .find_map(|payload| match payload {
                        Ok(wasmparser::Payload::ModuleSection {
                            unchecked_range, ..
                        }) => Some(
                            &bytes[unchecked_range.start as usize..unchecked_range.end as usize],
                        ),
                        _ => None,
                    })
                    .context("missing QuickJS core")?;
                fs::write(engine, core)?;
                fs::write(
                    out.join(&revision).join("operations.json"),
                    include_str!(
                        "operations.json"
                    ),
                )?;
            }
            fs::write(runtime.join("guest.js"), include_str!("quickjs.mjs"))?;
        } else {
            let component = runtime.join("component.wasm");
            fs::write(
                &component,
                STANDARD.decode(entry["wasm"].as_str().unwrap())?,
            )?;

            ensure!(
                tool(&root, "node", crate::credentials::is_sandbox_inner())?
                    .args([
                        "--input-type=module",
                        "--eval",
                        include_str!("transpile.mjs")
                    ])
                    .arg(component)
                    .arg(&runtime)
                    .stderr(std::process::Stdio::inherit())
                    .status()
                    .context("install Node for local native WASM")?
                    .success(),
                "cannot prepare local component {name}, install @bytecodealliance/jco-transpile"
            );
        }
        fs::write(runtime.join("package.json"), r#"{"type":"module"}"#)?;
        fs::write(
            runtime.join("worker.mjs"),
            include_str!("function-worker.mjs"),
        )?;
        let mut config = entry["config"].clone();
        config["kind"] = json!(if entry.get("js").is_some() {
            "js"
        } else {
            "wasm"
        });
        configs.insert(name.clone(), config);
        println!("Built {name}");
    }
    let mut manifest = tempfile::NamedTempFile::new_in(&out)?;
    serde_json::to_writer(
        &mut manifest,
        &json!({"revision":revision,"functions":configs}),
    )?;
    manifest.persist(out.join("manifest.json"))?;
    Ok(())
}

pub(crate) async fn invoke_local(command: Command) -> Result<()> {
    let Command::Invoke {
        name, input, port, ..
    } = command
    else {
        unreachable!()
    };
    validate_name(&name)?;
    let base = format!("http://localhost:{port}");
    let client = crate::http::client_builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let session: Value =
        successful_json(client.get(format!("{base}/_maypop/session")).send().await?).await?;
    let response = client
        .post(format!("{base}/app-api/functions/{name}/invoke"))
        .bearer_auth(session["token"].as_str().context("missing local token")?)
        .json(&serde_json::from_str::<Value>(&input)?)
        .send()
        .await?;
    let result: Value = if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        response.json().await?
    } else {
        successful_json(response).await?
    };
    println!("{result}");
    Ok(())
}

async fn deploy(http: &reqwest::Client, api: &str, id: &str, bundle: Value) -> Result<Value> {
    successful_json_for(
        reqwest::Method::PUT,
        http.put(format!("{}/apps/{id}/functions", api.trim_end_matches('/')))
            .json(&bundle)
            .send()
            .await?,
    )
    .await
}

pub(crate) async fn run(s: Session, command: Command, json: bool) -> Result<()> {
    let api = s.api_url.trim_end_matches('/');
    let result = if matches!(command, Command::Deploy) {
        let bundle = build(&std::env::current_dir()?, false)?.context("missing [functions]")?;
        deploy(&s.http, api, &s.app_id.to_string(), bundle).await?
    } else {
        #[derive(serde::Deserialize)]
        struct Mint {
            token: String,
        }
        let mint: Mint = successful_json(
            s.http
                .post(format!("{api}/app-sessions"))
                .json(&json!({"appId":s.app_id}))
                .send()
                .await?,
        )
        .await?;
        let base = format!("{api}/app-api/functions");
        let invoking = matches!(command, Command::Invoke { .. });
        let request = match command {
            Command::List => s.http.get(base),
            Command::Invoke { name, input, .. } => {
                validate_name(&name)?;
                s.http
                    .post(format!("{base}/{name}/invoke"))
                    .json(&serde_json::from_str::<Value>(&input)?)
            }
            Command::Status { execution_id } => {
                s.http.get(format!("{base}/executions/{execution_id}"))
            }
            Command::Logs { name: Some(id) } if uuid::Uuid::parse_str(&id).is_ok() => {
                s.http.get(format!("{base}/executions/{id}"))
            }
            Command::Logs { name } => s
                .http
                .get(format!("{base}/executions"))
                .query(&[("function", name)]),
            Command::Stats {
                function,
                user,
                days,
            } => s.http.get(format!("{base}/stats")).query(&[
                ("function", function),
                ("days", days.map(|n| n.to_string())),
                ("user", user.map(|id| id.to_string())),
            ]),
            _ => unreachable!(),
        };
        let response = request.bearer_auth(mint.token).send().await?;
        if invoking && response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let result = response.json::<Value>().await?;
            ensure!(result["status"] == "rate_limited", "request throttled");
            result
        } else {
            successful_json(response).await?
        }
    };
    println!(
        "{}",
        if json {
            result.to_string()
        } else {
            serde_json::to_string_pretty(&result)?
        }
    );
    Ok(())
}
