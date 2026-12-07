//! Runtime configuration for `ani-tui`.
//!
//! Provider-facing settings (curl binary, cipher flags, history location,
//! sub/dub mode, quality, extra mpv flags) are read through the shared
//! `ani_rs::config::Settings` so the TUI and the CLI stay in sync. The few
//! TUI-specific knobs are exposed as command-line flags or `ANI_TUI_*`
//! environment variables.

use anyhow::{bail, Context, Result};
use clap::{Parser, ValueEnum};
use std::collections::HashMap;
use std::path::PathBuf;

/// Terminal image protocol to use for posters.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum ProtocolArg {
    /// Detect the best protocol supported by the terminal.
    Auto,
    /// Kitty graphics protocol.
    Kitty,
    /// Sixel.
    Sixel,
    /// iTerm2 inline images.
    Iterm2,
    /// Unicode half-blocks (works everywhere, lower quality).
    Halfblocks,
    /// Disable images entirely.
    None,
}

impl ProtocolArg {
    fn from_env(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "kitty" => Some(Self::Kitty),
            "sixel" => Some(Self::Sixel),
            "iterm" | "iterm2" => Some(Self::Iterm2),
            "halfblocks" | "half" | "blocks" => Some(Self::Halfblocks),
            "none" | "off" | "0" => Some(Self::None),
            _ => None,
        }
    }
}

#[derive(Parser, Debug)]
#[command(
    name = "ani-tui",
    version,
    about = "Browse and watch anime from the terminal",
    long_about = "A terminal UI for hianime. Search for anime, preview posters while \
                  browsing, pick an episode and play it with mpv."
)]
pub struct Args {
    /// Initial search query.
    #[arg(value_name = "QUERY")]
    pub query: Vec<String>,

    /// Play the dubbed version.
    #[arg(long)]
    pub dub: bool,

    /// Preferred video quality (best, worst or a resolution such as 1080).
    #[arg(short, long)]
    pub quality: Option<String>,

    /// Disable poster images.
    #[arg(long)]
    pub no_images: bool,

    /// Terminal image protocol [default: auto].
    #[arg(long, value_enum)]
    pub protocol: Option<ProtocolArg>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Sub,
    Dub,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Sub => "sub",
            Mode::Dub => "dub",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Sub => "SUB",
            Mode::Dub => "DUB",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Mode::Sub => Mode::Dub,
            Mode::Dub => Mode::Sub,
        }
    }

    fn from_env(value: &str) -> Self {
        if value.eq_ignore_ascii_case("dub") {
            Mode::Dub
        } else {
            Mode::Sub
        }
    }
}

/// How to invoke mpv (handles the flatpak variant the CLI knows about).
#[derive(Clone, Debug)]
pub struct MpvCommand {
    pub program: String,
    pub prefix: Vec<String>,
}

pub struct Config {
    pub initial_query: String,
    pub mode: Mode,
    pub quality: String,
    pub protocol: ProtocolArg,
    pub no_images: bool,
    pub cache_dir: PathBuf,
    pub histfile: PathBuf,
    /// `anime_id -> last watched episode` loaded from the shared history file.
    pub history: HashMap<String, String>,
    pub player_flags: Vec<String>,
    pub curl_exe: String,
    pub cipher_flags: Vec<String>,
    pub mpv: MpvCommand,
}

impl Config {
    pub fn load() -> Result<Self> {
        let args = Args::parse();
        let settings = ani_rs::config::Settings::from_env();

        let mode = if args.dub {
            Mode::Dub
        } else {
            Mode::from_env(&settings.mode)
        };
        let quality = args.quality.unwrap_or_else(|| settings.quality.clone());

        let protocol = args
            .protocol
            .or_else(|| {
                std::env::var("ANI_TUI_PROTOCOL")
                    .ok()
                    .and_then(|value| ProtocolArg::from_env(&value))
            })
            .unwrap_or(ProtocolArg::Auto);

        let no_images = args.no_images
            || std::env::var("ANI_TUI_NO_IMAGES")
                .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
                .unwrap_or(false)
            || protocol == ProtocolArg::None;

        let cache_dir = cache_dir()?;
        std::fs::create_dir_all(&cache_dir)
            .with_context(|| format!("could not create cache dir {}", cache_dir.display()))?;

        let history = ani_rs::history::load(&settings.histfile)
            .into_iter()
            .map(|entry| (entry.anime_id, entry.ep_no))
            .collect();

        let mpv = mpv_command(&settings.player_function);
        if !ani_rs::util::command_exists(&mpv.program) {
            bail!(
                "mpv not found (looked for `{}`). Install mpv or add it to PATH.",
                mpv.program
            );
        }

        Ok(Self {
            initial_query: args.query.join(" "),
            mode,
            quality,
            protocol,
            no_images,
            cache_dir,
            histfile: settings.histfile,
            history,
            player_flags: split_flags(&settings.player_extra_flags),
            curl_exe: settings.curl_exe,
            cipher_flags: settings.cipher_flags,
            mpv,
        })
    }

    /// Record an episode in the shared history file and the in-memory map.
    pub fn remember(&mut self, anime_id: &str, title: &str, episode: &str) {
        ani_rs::history::update(&self.histfile, episode, anime_id, title);
        self.history
            .insert(anime_id.to_string(), episode.to_string());
    }
}

fn mpv_command(player_function: &str) -> MpvCommand {
    if player_function.contains("flatpak") && player_function.contains("mpv") {
        MpvCommand {
            program: "flatpak".to_string(),
            prefix: vec!["run".to_string(), "io.mpv.Mpv".to_string()],
        }
    } else if player_function.contains("mpv") {
        MpvCommand {
            program: player_function.to_string(),
            prefix: Vec::new(),
        }
    } else {
        // The TUI is mpv-only; ignore e.g. ANI_CLI_PLAYER=vlc.
        MpvCommand {
            program: "mpv".to_string(),
            prefix: Vec::new(),
        }
    }
}

fn cache_dir() -> Result<PathBuf> {
    if let Ok(dir) = std::env::var("ANI_TUI_CACHE_DIR") {
        return Ok(PathBuf::from(dir));
    }
    if let Ok(dir) = std::env::var("XDG_CACHE_HOME") {
        return Ok(PathBuf::from(dir).join("ani-tui"));
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set and neither is XDG_CACHE_HOME")?;
    Ok(home.join(".cache").join("ani-tui"))
}

pub fn split_flags(flags: &str) -> Vec<String> {
    flags.split_whitespace().map(str::to_string).collect()
}
