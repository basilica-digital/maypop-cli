//! Authenticated media generation commands.

use std::{fs, path::Path};

use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    commands::AudioKind,
    credentials::TokenOverride,
    http as http_request,
    user_commands::{client, required_token, successful_json},
};

#[derive(Deserialize)]
struct ImageResponse {
    data: Vec<ImageData>,
}

#[derive(Deserialize)]
struct ImageData {
    b64_json: Option<String>,
}

#[derive(Deserialize)]
struct AudioResponse {
    audio: String,
}

#[derive(Deserialize)]
struct VideoResponse {
    video: String,
}

/// The Maypop account a generation is made as and billed to.
#[derive(Clone, Copy)]
pub(crate) struct Account<'a> {
    pub(crate) api_url: &'a str,
    pub(crate) profile: Option<&'a str>,
    pub(crate) token: Option<TokenOverride<'a>>,
}

impl Account<'_> {
    fn client(self) -> Result<reqwest::Client> {
        let token = required_token(self.api_url, self.profile, self.token)?;
        client(Some(&token))
    }

    fn url(self, path: &str) -> String {
        format!("{}{path}", trim_url(self.api_url))
    }
}

/// What a video generation asks for besides its prompt.
pub(crate) struct VideoOptions<'a> {
    pub(crate) model: &'a str,
    pub(crate) duration: u32,
    pub(crate) resolution: &'a str,
    pub(crate) ratio: &'a str,
    pub(crate) generate_audio: bool,
    pub(crate) seed: Option<i32>,
}

/// Generate one image and write its decoded PNG bytes to disk.
pub(crate) async fn generate_image(
    account: Account<'_>,
    prompt: &str,
    output: &Path,
    tier: &str,
    size: &str,
    force: bool,
) -> Result<()> {
    validate_prompt(prompt)?;
    prepare_output(output, &["png"], force)?;
    let http = account.client()?;
    let response = http_request::json(
        http.post(account.url("/ai/images/generations")),
        &json!({
            "prompt": prompt.trim(),
            "tier": tier,
            "size": size,
            "n": 1,
            "response_format": "b64_json",
            "watermark": false,
        }),
    )?
    .send()
    .await
    .context("could not generate the image")?;
    let generated = successful_json::<ImageResponse>(response).await?;
    let encoded = generated
        .data
        .into_iter()
        .next()
        .and_then(|image| image.b64_json)
        .context("Maypop returned no image data")?;
    write_base64(output, &encoded, "image")
}

pub(crate) struct AudioOptions<'a> {
    pub(crate) kind: AudioKind,
    pub(crate) duration: Option<f64>,
    pub(crate) looping: bool,
    pub(crate) format: Option<&'a str>,
}

fn audio_request(prompt: &str, extension: &str, options: AudioOptions<'_>) -> Result<Value> {
    let AudioOptions {
        kind,
        duration,
        looping,
        format,
    } = options;
    let format = format.unwrap_or(extension);
    if format != extension {
        bail!("audio format `{format}` does not match the .{extension} output path");
    }
    if kind == AudioKind::Music && format != "mp3" {
        bail!("music output must end in .mp3");
    }
    if kind != AudioKind::Sfx && (duration.is_some() || looping) {
        bail!("`--duration` and `--loop` need `--kind sfx`");
    }
    if duration.is_some_and(|seconds| !(0.5..=30.0).contains(&seconds)) {
        bail!("sound effects must last 0.5 to 30 seconds");
    }
    if looping && format != "mp3" {
        bail!("looping sound effects must end in .mp3");
    }
    let mut request = json!({
        "prompt": prompt.trim(),
        "kind": kind.as_str(),
        "audio_config": { "format": format },
    });
    if let Some(seconds) = duration {
        request["duration_seconds"] = Value::from(seconds);
    }
    if looping {
        request["loop"] = Value::Bool(true);
    }
    Ok(request)
}

/// Generate audio and write its decoded MP3 or WAV bytes to disk.
pub(crate) async fn generate_audio(
    account: Account<'_>,
    prompt: &str,
    output: &Path,
    options: AudioOptions<'_>,
    force: bool,
) -> Result<()> {
    validate_prompt(prompt)?;
    let extension = output_extension(output)?;
    if !matches!(extension.as_str(), "mp3" | "wav") {
        bail!("audio output must end in .mp3 or .wav");
    }
    let request = audio_request(prompt, &extension, options)?;
    prepare_output(output, &["mp3", "wav"], force)?;
    let http = account.client()?;
    let response = http_request::json(http.post(account.url("/ai/audio/generations")), &request)?
        .send()
        .await
        .context("could not generate the audio")?;
    let generated = successful_json::<AudioResponse>(response).await?;
    write_base64(output, &generated.audio, "audio")
}

/// Generate a video and write its decoded MP4 bytes to disk.
pub(crate) async fn generate_video(
    account: Account<'_>,
    prompt: &str,
    output: &Path,
    options: VideoOptions<'_>,
    force: bool,
) -> Result<()> {
    let VideoOptions {
        model,
        duration,
        resolution,
        ratio,
        generate_audio,
        seed,
    } = options;
    validate_prompt(prompt)?;
    if model == "fast" && duration > 15 {
        bail!("fast video generation supports at most 15 seconds; use `--model quality`");
    }
    prepare_output(output, &["mp4"], force)?;
    let http = account.client()?;
    let mut payload = Map::from_iter([
        ("prompt".into(), Value::String(prompt.trim().into())),
        ("model".into(), Value::String(model.into())),
        ("duration".into(), Value::from(duration)),
        ("resolution".into(), Value::String(resolution.into())),
        ("ratio".into(), Value::String(ratio.into())),
        ("generate_audio".into(), Value::Bool(generate_audio)),
    ]);
    if let Some(seed) = seed {
        payload.insert("seed".into(), Value::from(seed));
    }
    let response = http_request::json(
        http.post(account.url("/ai/videos/generations")),
        &Value::Object(payload),
    )?
    .send()
    .await
    .context("could not generate the video")?;
    let generated = successful_json::<VideoResponse>(response).await?;
    write_base64(output, &generated.video, "video")
}

fn validate_prompt(prompt: &str) -> Result<()> {
    if prompt.trim().is_empty() {
        bail!("prompt cannot be empty");
    }
    Ok(())
}

fn prepare_output(path: &Path, extensions: &[&str], force: bool) -> Result<()> {
    let extension = output_extension(path)?;
    if !extensions.contains(&extension.as_str()) {
        bail!(
            "output must use one of these extensions: {}",
            extensions
                .iter()
                .map(|extension| format!(".{extension}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if path.exists() && !force {
        bail!(
            "{} already exists; pass `--force` to replace it",
            path.display()
        );
    }
    if path.is_dir() {
        bail!("{} is a directory", path.display());
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("could not create {}", parent.display()))?;
    }
    Ok(())
}

fn output_extension(path: &Path) -> Result<String> {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .with_context(|| format!("{} has no valid file extension", path.display()))
}

fn write_base64(path: &Path, encoded: &str, kind: &str) -> Result<()> {
    let bytes = STANDARD
        .decode(encoded)
        .with_context(|| format!("Maypop returned invalid base64 {kind} data"))?;
    fs::write(path, &bytes).with_context(|| format!("could not write {}", path.display()))?;
    println!("Wrote {} bytes to {}", bytes.len(), path.display());
    Ok(())
}

fn trim_url(url: &str) -> &str {
    url.trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_validation_refuses_overwrites_and_wrong_extensions() {
        let directory = std::env::temp_dir().join(format!("maypop-ai-{}", uuid::Uuid::new_v4()));
        let existing = directory.join("image.png");
        fs::create_dir_all(&directory).unwrap();
        fs::write(&existing, b"old").unwrap();

        assert!(
            prepare_output(&existing, &["png"], false)
                .unwrap_err()
                .to_string()
                .contains("--force")
        );
        assert!(prepare_output(&existing, &["png"], true).is_ok());
        assert!(prepare_output(&directory.join("image.jpg"), &["png"], false).is_err());

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn sound_effect_flags_reach_the_request_and_are_refused_for_other_kinds() {
        let request = |kind, duration, looping, extension: &str| {
            audio_request(
                " bell ",
                extension,
                AudioOptions {
                    kind,
                    duration,
                    looping,
                    format: None,
                },
            )
        };
        assert_eq!(
            request(AudioKind::Sfx, Some(1.5), true, "mp3").unwrap(),
            json!({"prompt": "bell", "kind": "sfx", "audio_config": {"format": "mp3"},
                "duration_seconds": 1.5, "loop": true})
        );
        assert_eq!(
            request(AudioKind::Speech, None, false, "wav").unwrap(),
            json!({"prompt": "bell", "kind": "speech", "audio_config": {"format": "wav"}})
        );
        for (kind, duration, looping, extension) in [
            (AudioKind::Speech, Some(2.0), false, "mp3"),
            (AudioKind::Music, None, true, "mp3"),
            (AudioKind::Music, None, false, "wav"),
            (AudioKind::Sfx, Some(0.4), false, "mp3"),
            (AudioKind::Sfx, Some(f64::NAN), false, "mp3"),
            (AudioKind::Sfx, None, true, "wav"),
        ] {
            assert!(request(kind, duration, looping, extension).is_err());
        }
    }

    #[test]
    fn base64_writer_decodes_binary_media() {
        let directory = std::env::temp_dir().join(format!("maypop-ai-{}", uuid::Uuid::new_v4()));
        let output = directory.join("sound.mp3");
        prepare_output(&output, &["mp3"], false).unwrap();

        write_base64(&output, "AAECAw==", "audio").unwrap();
        assert_eq!(fs::read(&output).unwrap(), [0, 1, 2, 3]);

        fs::remove_dir_all(directory).unwrap();
    }
}
