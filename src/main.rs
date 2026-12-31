mod ai;
mod app_session;
mod auth;
mod bundle_upload;
mod commands;
mod credentials;
mod data;
mod functions;
mod http;
mod mcp;
mod policy;
mod products;
mod project;
mod references;
mod user_commands;

use std::process::ExitCode;

use anyhow::Result;
#[cfg(feature = "admin")]
use anyhow::bail;
use clap::{CommandFactory, FromArgMatches, parser::ValueSource};
use commands::*;
#[cfg(feature = "admin")]
use reqwest::header;
#[cfg(feature = "admin")]
use serde_json::json;

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(e) = run().await {
        eprintln!("Error: {e:#}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

async fn run() -> Result<()> {
    let matches = Cli::command().get_matches();
    let explicit_url = matches.value_source("url") == Some(ValueSource::CommandLine);
    let Cli {
        url,
        profile,
        token,
        token_fd,
        command,
    } = Cli::from_arg_matches(&matches)?;
    let token_from_fd = token_from_fd(token_fd);
    let token =
        token
            .as_deref()
            .or(token_from_fd.as_deref())
            .map(|token| credentials::TokenOverride {
                token,
                explicit_url: explicit_url.then_some(url.as_deref()).flatten(),
            });
    let profile_name = credentials::selected_profile(profile.as_deref())?;
    match command {
        Commands::Auth {
            no_browser,
            device_name,
        } => {
            let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
            let client = crate::http::client();
            let device_name = device_name.unwrap_or_else(auth::default_device_name);
            let credentials =
                auth::authenticate(&client, &api_url, &device_name, no_browser).await?;
            let username = credentials.user.username.clone();
            let path = credentials::save(&profile_name, credentials)?;
            println!("\nSigned in as @{username}.");
            println!("Profile: {profile_name}");
            println!("Credentials saved to {}", path.display());
            Ok(())
        }
        Commands::Init {
            path,
            name,
            description,
            visibility,
        } => {
            let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
            let selected_profile =
                endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
            user_commands::init(
                &api_url,
                token,
                selected_profile,
                &path,
                name.as_deref(),
                description.as_deref(),
                visibility.as_deref(),
            )
            .await
        }
        Commands::Reference {
            command:
                ReferenceCommands::Import {
                    app_id,
                    path,
                    stdin,
                },
        } => {
            let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
            let selected_profile =
                endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
            references::import(&api_url, selected_profile, token, app_id, &path, stdin).await
        }
        Commands::Dev { args } => project::dev(args),
        Commands::Functions { app, command, json } => {
            if matches!(command, functions::Command::Invoke { local: true, .. }) {
                return functions::invoke_local(command).await;
            }
            if matches!(command, functions::Command::Bundle) {
                return functions::print_bundle();
            }
            if matches!(command, functions::Command::Build) {
                return functions::build_local(true);
            }
            let profile = endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
            let session = app_session::open_session(profile, url.as_deref(), token, app)?;
            functions::run(session, command, json).await
        }
        Commands::Publish {
            changelog,
            sandbox_build,
            prebuilt_digest,
        } => {
            user_commands::publish(
                profile.as_deref(),
                token,
                changelog.as_deref(),
                sandbox_build,
                prebuilt_digest.as_deref(),
            )
            .await
        }
        Commands::Policy {
            command: PolicyCommands::Check { json },
        } => policy::check(json),
        Commands::Migrate => user_commands::migrate(profile.as_deref(), token).await,
        Commands::Info => user_commands::info(profile.as_deref(), token).await,
        Commands::App {
            command: AppCommands::Apply,
        } => user_commands::apply(profile.as_deref(), token).await,
        Commands::Data { app, json, command } => {
            let selected_profile =
                endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
            let session = app_session::open_session(selected_profile, url.as_deref(), token, app)?;
            match command {
                DataCommands::Kv { command } => match command {
                    KvCommands::Ls {
                        prefix,
                        limit,
                        cursor,
                    } => data::kv_ls(&session, json, prefix.as_deref(), limit, cursor.as_deref())
                        .await
                        .map(|_| ()),
                    KvCommands::Get { key } => data::kv_get(&session, json, &key).await,
                    KvCommands::Set { key, value, yes } => {
                        data::kv_set(&session, json, &key, &value, yes)
                            .await
                            .map(|_| ())
                    }
                    KvCommands::Rm { key, yes } => {
                        data::kv_rm(&session, json, &key, yes).await.map(|_| ())
                    }
                },
                DataCommands::Drive { command } => match command {
                    DriveCommands::Ls {
                        prefix,
                        limit,
                        cursor,
                    } => {
                        data::drive_ls(&session, json, prefix.as_deref(), limit, cursor.as_deref())
                            .await
                            .map(|_| ())
                    }
                    DriveCommands::Get { name, output } => {
                        data::drive_get(&session, json, &name, output.as_deref()).await
                    }
                    DriveCommands::Put { file, name, yes } => {
                        data::drive_put(&session, json, &file, name.as_deref(), yes)
                            .await
                            .map(|_| ())
                    }
                    DriveCommands::Rm { name, yes } => {
                        data::drive_rm(&session, json, &name, yes).await.map(|_| ())
                    }
                },
            }
        }
        Commands::Products { app, json, command } => {
            let selected_profile =
                endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
            let session = app_session::open_session(selected_profile, url.as_deref(), token, app)?;
            products::run(&session, command, json).await
        }
        Commands::Status => {
            let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
            let selected_profile =
                endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
            user_commands::status(&api_url, selected_profile, token).await
        }
        Commands::Ai { command } => {
            let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
            let selected_profile =
                endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
            let account = ai::Account {
                api_url: &api_url,
                profile: selected_profile,
                token,
            };
            match command {
                AiCommands::Image {
                    prompt,
                    output,
                    tier,
                    size,
                    force,
                } => {
                    ai::generate_image(account, &prompt, &output, tier.as_str(), &size, force).await
                }
                AiCommands::Audio {
                    prompt,
                    output,
                    kind,
                    duration,
                    looping,
                    format,
                    force,
                } => {
                    ai::generate_audio(
                        account,
                        &prompt,
                        &output,
                        ai::AudioOptions {
                            kind,
                            duration,
                            looping,
                            format: format.map(AudioFormat::as_str),
                        },
                        force,
                    )
                    .await
                }
                AiCommands::Video {
                    prompt,
                    output,
                    model,
                    duration,
                    resolution,
                    ratio,
                    generate_audio,
                    seed,
                    force,
                } => {
                    ai::generate_video(
                        account,
                        &prompt,
                        &output,
                        ai::VideoOptions {
                            model: model.as_str(),
                            duration,
                            resolution: resolution.as_str(),
                            ratio: ratio.as_str(),
                            generate_audio,
                            seed,
                        },
                        force,
                    )
                    .await
                }
            }
        }
        Commands::Mcp { command } => match command {
            McpCommands::List { json } => {
                let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
                let selected_profile =
                    endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
                mcp::list(&api_url, selected_profile, token, json).await
            }
            McpCommands::Connect {
                name,
                url: server_url,
                header_env,
            } => {
                let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
                let selected_profile =
                    endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
                mcp::connect(
                    &api_url,
                    selected_profile,
                    token,
                    &name,
                    &server_url,
                    &header_env,
                )
                .await
            }
            McpCommands::Disconnect { integration } => {
                let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
                let selected_profile =
                    endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
                mcp::disconnect(&api_url, selected_profile, token, &integration).await
            }
            McpCommands::Tools {
                integration,
                app,
                json,
            } => {
                if app {
                    mcp::app_tools(profile.as_deref(), token, &integration, json).await
                } else {
                    let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
                    let selected_profile =
                        endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
                    mcp::tools(&api_url, selected_profile, token, &integration, json).await
                }
            }
            McpCommands::Call {
                integration,
                tool,
                arguments,
                app,
            } => {
                if app {
                    mcp::app_call(profile.as_deref(), token, &integration, &tool, &arguments).await
                } else {
                    let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
                    let selected_profile =
                        endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
                    mcp::call(
                        &api_url,
                        selected_profile,
                        token,
                        &integration,
                        &tool,
                        &arguments,
                    )
                    .await
                }
            }
            McpCommands::Linked { json } => mcp::linked(profile.as_deref(), token, json).await,
            McpCommands::Link { integration } => {
                mcp::link(profile.as_deref(), token, &integration).await
            }
            McpCommands::Unlink { integration } => {
                mcp::unlink(profile.as_deref(), token, &integration).await
            }
        },
        Commands::Profile {
            command: ProfileCommands::List,
        } => list_profiles(),
        Commands::Profile {
            command: ProfileCommands::SetDefault { name },
        } => {
            let path = credentials::set_default(&name)?;
            println!("Default profile: {name}");
            println!("Credentials saved to {}", path.display());
            Ok(())
        }
        Commands::GitCredential { operation } => {
            let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
            user_commands::git_credential(&operation, &api_url, profile.as_deref())
        }
        #[cfg(feature = "admin")]
        command => {
            let api_url = credentials::api_url_for(&profile_name, url.as_deref())?;
            let selected_profile =
                endpoint_profile(profile.as_deref(), url.as_deref(), &profile_name);
            admin::run_admin(&api_url, selected_profile, token, command).await
        }
    }
}

fn endpoint_profile<'a>(
    explicit_profile: Option<&'a str>,
    explicit_url: Option<&str>,
    default_profile: &'a str,
) -> Option<&'a str> {
    explicit_profile.or_else(|| explicit_url.is_none().then_some(default_profile))
}

pub(crate) fn token_from_fd(raw: Option<i32>) -> Option<String> {
    #[cfg(unix)]
    {
        use std::{
            io::Read,
            os::fd::{FromRawFd, RawFd},
        };
        let raw: RawFd = raw?;
        if raw < 3 {
            return None;
        }
        // SAFETY: --token-fd names a pipe the parent opened for this process only; taking it
        // closes the fd before build.command runs.
        let mut file = unsafe { std::fs::File::from_raw_fd(raw) };
        let mut buf = String::new();
        file.read_to_string(&mut buf).ok()?;
        drop(file);
        let token = buf.trim();
        if token.is_empty() {
            None
        } else {
            Some(token.to_owned())
        }
    }
    #[cfg(not(unix))]
    {
        let _ = raw;
        None
    }
}

fn list_profiles() -> Result<()> {
    let profiles = credentials::profiles()?;
    if profiles.is_empty() {
        println!("No profiles configured. Run `maypop auth` to create one.");
        return Ok(());
    }
    for profile in profiles {
        let default = if profile.is_default { " (default)" } else { "" };
        println!(
            "{}{default}\t{}\t@{}",
            profile.name, profile.credentials.api_url, profile.credentials.user.username
        );
    }
    Ok(())
}

#[cfg(feature = "admin")]
mod admin;

#[cfg(test)]
mod tests;
