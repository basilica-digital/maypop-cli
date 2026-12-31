use super::*;

#[derive(Subcommand)]
pub(crate) enum AiCommands {
    /// Generate a PNG image
    Image {
        /// Description of the image to generate
        #[arg(long)]
        prompt: String,
        /// Destination PNG path
        #[arg(short, long)]
        output: PathBuf,
        /// Generation tier: smart for a key image, pro for a hero image or detailed text
        #[arg(long, value_enum, default_value = "lite")]
        tier: ImageTier,
        /// Resolution preset or WIDTHxHEIGHT pixels
        #[arg(long, default_value = "2K")]
        size: String,
        /// Replace an existing destination file
        #[arg(long)]
        force: bool,
    },
    /// Generate an MP3 or WAV audio file
    Audio {
        /// Description of the audio to generate
        #[arg(long)]
        prompt: String,
        /// Destination .mp3 or .wav path
        #[arg(short, long)]
        output: PathBuf,
        /// What to generate: sfx for a chime or effect, music for a full track
        #[arg(long, visible_alias = "type", value_enum, default_value = "speech")]
        kind: AudioKind,
        /// Sound effect length in seconds, 0.5 to 30 (sfx only)
        #[arg(long)]
        duration: Option<f64>,
        /// Make the sound effect loop smoothly; needs .mp3 (sfx only)
        #[arg(long = "loop")]
        looping: bool,
        /// Audio format; defaults to the destination extension
        #[arg(long, value_enum)]
        format: Option<AudioFormat>,
        /// Replace an existing destination file
        #[arg(long)]
        force: bool,
    },
    /// Generate an MP4 video
    Video {
        /// Description of the scene, motion, camera, and sound
        #[arg(long)]
        prompt: String,
        /// Destination MP4 path
        #[arg(short, long)]
        output: PathBuf,
        /// Generation model
        #[arg(long, value_enum, default_value = "fast")]
        model: VideoModel,
        /// Duration in seconds; fast supports up to 15, quality up to 30
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u32).range(4..=30))]
        duration: u32,
        /// Output resolution
        #[arg(long, value_enum, default_value = "720p")]
        resolution: VideoResolution,
        /// Output aspect ratio
        #[arg(long, value_enum, default_value = "16:9")]
        ratio: VideoRatio,
        /// Include synchronized audio
        #[arg(long)]
        generate_audio: bool,
        /// Optional deterministic provider seed
        #[arg(long)]
        seed: Option<i32>,
        /// Replace an existing destination file
        #[arg(long)]
        force: bool,
    },
}

#[derive(Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum ImageTier {
    #[default]
    #[value(alias = "fast")]
    Lite,
    Smart,
    #[value(alias = "quality")]
    Pro,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum AudioKind {
    #[default]
    Speech,
    Music,
    Sfx,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum AudioFormat {
    Mp3,
    Wav,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum VideoModel {
    #[default]
    Fast,
    Quality,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum VideoResolution {
    #[value(name = "480p")]
    P480,
    #[default]
    #[value(name = "720p")]
    P720,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum VideoRatio {
    #[default]
    #[value(name = "16:9")]
    SixteenNine,
    #[value(name = "9:16")]
    NineSixteen,
    #[value(name = "4:3")]
    FourThree,
    #[value(name = "3:4")]
    ThreeFour,
    #[value(name = "1:1")]
    OneOne,
    #[value(name = "21:9")]
    TwentyOneNine,
}
