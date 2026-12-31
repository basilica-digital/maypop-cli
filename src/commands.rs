//! Command definitions for Maypop product and administrative workflows.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(name = "maypop")]
#[command(version)]
#[command(about = "Build and manage Maypop apps", long_about = None)]
pub(crate) struct Cli {
    /// Base URL override for the Maypop backend
    #[arg(
        short,
        long,
        visible_alias = "api-url",
        env = "MAYPOP_URL",
        global = true
    )]
    pub(crate) url: Option<String>,

    /// Named profile to use instead of the configured default
    #[arg(long, env = "MAYPOP_PROFILE", global = true)]
    pub(crate) profile: Option<String>,

    /// Access token override; defaults to the token saved by `maypop auth`
    #[arg(
        short,
        long,
        env = "MAYPOP_TOKEN",
        hide_env_values = true,
        global = true
    )]
    pub(crate) token: Option<String>,

    #[arg(long = "token-fd", global = true, hide = true)]
    pub(crate) token_fd: Option<i32>,

    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    /// Sign in to Maypop through your browser
    Auth {
        /// Print the approval URL without opening a browser
        #[arg(long)]
        no_browser: bool,
        /// Name shown on the browser approval page
        #[arg(long)]
        device_name: Option<String>,
    },
    /// Create an app and configure its Git remote and framework adapter
    Init {
        /// Directory to initialize
        #[arg(default_value = ".")]
        path: PathBuf,
        /// App name; overrides maypop.toml and otherwise defaults to the directory name
        #[arg(short, long)]
        name: Option<String>,
        /// App description; overrides maypop.toml
        #[arg(short, long)]
        description: Option<String>,
        /// Initial app visibility; overrides maypop.toml and otherwise defaults to private
        #[arg(long, value_parser = ["private", "unlisted", "public"])]
        visibility: Option<String>,
    },
    /// Import other apps as local source references
    Reference {
        #[command(subcommand)]
        command: ReferenceCommands,
    },
    /// Launch this project's framework dev script
    Dev {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    Functions {
        #[arg(long, global = true)]
        app: Option<uuid::Uuid>,
        #[arg(long, global = true)]
        json: bool,
        #[command(subcommand)]
        command: crate::functions::Command,
    },
    /// Build the app and publish it with the current Git HEAD
    Publish {
        /// Optional release note for this version
        #[arg(long)]
        changelog: Option<String>,
        #[arg(long = "sandbox-build", hide = true)]
        sandbox_build: bool,
        #[arg(long = "prebuilt-digest", hide = true)]
        prebuilt_digest: Option<String>,
    },
    /// Check the access policies this app publishes
    Policy {
        #[command(subcommand)]
        command: PolicyCommands,
    },
    /// Move the Git remote onto this app's repository and push HEAD
    Migrate,
    /// Show the current app
    Info,
    /// Manage the app connected to the current repository
    App {
        #[command(subcommand)]
        command: AppCommands,
    },
    /// Inspect and change an app's KV entries and Drive files
    Data {
        /// App id. Defaults to the app this repository is connected to
        #[arg(long, global = true)]
        app: Option<uuid::Uuid>,
        /// Print machine-readable JSON
        #[arg(long, global = true)]
        json: bool,
        #[command(subcommand)]
        command: DataCommands,
    },
    /// Manage an app’s products and review proposals
    Products {
        /// App id. Defaults to the app this repository is connected to
        #[arg(long, global = true)]
        app: Option<uuid::Uuid>,
        /// Print machine-readable JSON
        #[arg(long, global = true)]
        json: bool,
        #[command(subcommand)]
        command: crate::products::ProductCommands,
    },
    /// Show backend health and the authenticated account
    Status,
    /// Generate media with the authenticated Maypop account
    Ai {
        #[command(subcommand)]
        command: AiCommands,
    },
    /// Connect MCP servers and manage their access to apps
    Mcp {
        #[command(subcommand)]
        command: McpCommands,
    },
    /// List profiles and select the default
    Profile {
        #[command(subcommand)]
        command: ProfileCommands,
    },
    /// Git credential-helper protocol; configured automatically by `maypop init`
    #[command(hide = true)]
    GitCredential { operation: String },
    #[cfg(feature = "admin")]
    /// Check the liveness probe of the backend
    Health,
    #[cfg(feature = "admin")]
    /// Get a signed PUT URL for a direct-to-GCS upload
    Presign {
        /// The Content ID (SHA-256 hex string) of the file
        cid: String,
    },
    #[cfg(feature = "admin")]
    /// Pull data from the Replicache sync engine
    Pull {
        /// The Replicache client cookie (defaults to null for a fresh sync)
        #[arg(short, long)]
        cookie: Option<String>,
    },
    #[cfg(feature = "admin")]
    /// Explore public apps in the catalog
    Explore {
        /// Search substring match against name and description
        #[arg(short, long)]
        query: Option<String>,
        /// Page size limit (defaults to 24 on the server)
        #[arg(short, long)]
        limit: Option<u64>,
    },
    #[cfg(feature = "admin")]
    /// Explore public apps using the custom ranking endpoint
    ExploreCustom {
        /// Search substring match against name and description
        #[arg(short, long)]
        query: Option<String>,
        /// Page number to fetch (0-indexed)
        #[arg(short, long)]
        page: Option<u64>,
        /// Page size limit
        #[arg(short, long)]
        limit: Option<u64>,
        /// Request debug information
        #[arg(short, long)]
        debug: bool,
    },
    #[cfg(feature = "admin")]
    /// Create a new app via the Replicache push endpoint
    CreateApp {
        /// The name of the app
        #[arg(short, long)]
        name: String,
        /// The description of the app
        #[arg(short, long)]
        description: Option<String>,
        /// The content CID (bundle ID). If omitted, uploads a dummy bundle automatically!
        #[arg(short = 'c', long)]
        content_cid: Option<String>,
        /// Visibility: "public" or "private"
        #[arg(short, long, default_value = "private")]
        visibility: String,
        /// Optional UUID for the new app (auto-generated if omitted)
        #[arg(long)]
        id: Option<String>,
        /// Path to a local directory to upload as the bundle content
        #[arg(long)]
        bundle_path: Option<String>,
        /// Entry point file within the bundle (defaults to index.html)
        #[arg(long, default_value = "index.html")]
        bundle_entry: String,
    },
    #[cfg(feature = "admin")]
    /// Save a PNG screenshot of a public app.
    ///
    /// Downloads the capture the render worker cached when the app's current
    /// bundle was published (static preview — app-session data won't load).
    /// An app with no cached capture yet returns 404.
    Screenshot {
        /// The app ID (UUID)
        id: String,
        /// Output path for the PNG (defaults to <id>.png)
        #[arg(short, long)]
        output: Option<String>,
        /// Cached capture to download: `full` (1280x800) or `card` (640x400)
        #[arg(long, value_enum, default_value_t = ScreenshotPreset::Full)]
        preset: ScreenshotPreset,
    },
    #[cfg(feature = "admin")]
    /// Upload a local directory as a bundle to GCS
    UploadBundle {
        /// Path to the local directory to upload
        #[arg(short, long)]
        path: String,
        /// Entry point file within the bundle (defaults to index.html)
        #[arg(short, long, default_value = "index.html")]
        entry: String,
    },
}

#[cfg(feature = "admin")]
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ScreenshotPreset {
    Full,
    Card,
}

#[cfg(feature = "admin")]
impl ScreenshotPreset {
    pub(crate) fn query_value(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Card => "card",
        }
    }
}

#[derive(Subcommand)]
pub(crate) enum AppCommands {
    /// Apply the [app] table from maypop.toml to Maypop
    Apply,
}

#[derive(Subcommand)]
pub(crate) enum PolicyCommands {
    /// Validate .maypop/kv-policy.json and .maypop/drive-policy.json offline
    Check {
        /// Print machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum ProfileCommands {
    /// List saved profiles
    List,
    /// Select the default profile used when `--profile` is omitted
    #[command(alias = "use")]
    SetDefault {
        /// Existing profile name
        name: String,
    },
}

impl ImageTier {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Lite => "lite",
            Self::Smart => "smart",
            Self::Pro => "pro",
        }
    }
}

impl AudioKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Speech => "speech",
            Self::Music => "music",
            Self::Sfx => "sfx",
        }
    }
}

impl AudioFormat {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
        }
    }
}

impl VideoModel {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Quality => "quality",
        }
    }
}

impl VideoResolution {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::P480 => "480p",
            Self::P720 => "720p",
        }
    }
}

impl VideoRatio {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::SixteenNine => "16:9",
            Self::NineSixteen => "9:16",
            Self::FourThree => "4:3",
            Self::ThreeFour => "3:4",
            Self::OneOne => "1:1",
            Self::TwentyOneNine => "21:9",
        }
    }
}

/// Source-reference operations that never create or publish an app.
#[derive(Subcommand)]
pub(crate) enum ReferenceCommands {
    /// Import the released source under .maypop/local/references
    Import {
        /// Source app ID
        app_id: uuid::Uuid,
        /// Destination app directory
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Read a source snapshot from stdin instead of authenticating
        #[arg(long)]
        stdin: bool,
    },
}

mod ai;
pub(crate) use ai::*;
mod data;
pub(crate) use data::*;
mod mcp;
pub(crate) use mcp::*;
