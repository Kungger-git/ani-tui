//! mpv integration.
//!
//! mpv is launched as an external window so the TUI stays usable while an
//! episode plays. A JSON IPC socket is used (when the platform supports unix
//! sockets) to follow playback progress without ever blocking the UI thread:
//! a small observer thread owns a connection, subscribes to `time-pos`,
//! `duration` and `pause`, and publishes the values through atomics.

use crate::config::MpvCommand;
use crate::jobs::PlayContext;
use anyhow::{Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub struct PlayRequest {
    pub url: String,
    pub referrer: String,
    pub sub_file: String,
    /// Human readable title, e.g. `One Piece Episode 5`.
    pub display_title: String,
    /// Extra arguments from `ANI_CLI_PLAYER_FLAGS`.
    pub extra_flags: Vec<String>,
    pub context: PlayContext,
}

#[derive(Default)]
struct PlaybackState {
    position: AtomicU64,
    duration: AtomicU64,
    paused: AtomicBool,
    quit: AtomicBool,
}

impl PlaybackState {
    fn position(&self) -> f64 {
        f64::from_bits(self.position.load(Ordering::Relaxed))
    }

    fn duration(&self) -> f64 {
        f64::from_bits(self.duration.load(Ordering::Relaxed))
    }
}

pub struct PlayerHandle {
    child: Child,
    socket: Option<PathBuf>,
    state: Arc<PlaybackState>,
    #[cfg(unix)]
    observer: Option<std::thread::JoinHandle<()>>,
    pub context: PlayContext,
    exited: bool,
}

impl PlayerHandle {
    pub fn spawn(mpv: &MpvCommand, request: &PlayRequest, sequence: u64) -> Result<Self> {
        let socket = socket_path(sequence);
        if let Some(path) = &socket {
            let _ = std::fs::remove_file(path);
        }

        let mut command = Command::new(&mpv.program);
        command
            .args(&mpv.prefix)
            .arg("--no-terminal")
            .arg("--really-quiet")
            .arg(format!("--force-media-title={}", request.display_title))
            .arg(format!("--referrer={}", request.referrer));
        if !request.sub_file.is_empty() {
            command.arg(format!("--sub-file={}", request.sub_file));
        }
        if let Some(path) = &socket {
            command.arg(format!("--input-ipc-server={}", path.display()));
        }
        for flag in &request.extra_flags {
            command.arg(flag);
        }
        command
            .arg(&request.url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let child = command
            .spawn()
            .with_context(|| format!("failed to launch {} (is mpv installed?)", mpv.program))?;

        let state = Arc::new(PlaybackState::default());
        #[cfg(unix)]
        let observer = socket.as_ref().map(|path| {
            let path = path.clone();
            let state = Arc::clone(&state);
            std::thread::Builder::new()
                .name("ani-tui-mpv-ipc".to_string())
                .spawn(move || observe(path, state))
                .expect("spawn mpv ipc observer")
        });

        Ok(Self {
            child,
            socket,
            state,
            #[cfg(unix)]
            observer,
            context: request.context.clone(),
            exited: false,
        })
    }

    /// Refresh process state. Progress comes from the observer thread, so this
    /// never blocks on the IPC socket.
    pub fn poll(&mut self) {
        if self.exited {
            return;
        }
        match self.child.try_wait() {
            Ok(Some(_status)) => {
                self.exited = true;
                self.state.quit.store(true, Ordering::Relaxed);
                self.cleanup_socket();
            }
            Ok(None) => {}
            Err(_) => {}
        }
    }

    pub fn is_exited(&self) -> bool {
        self.exited
    }

    pub fn position(&self) -> f64 {
        self.state.position()
    }

    pub fn duration(&self) -> f64 {
        self.state.duration()
    }

    pub fn paused(&self) -> bool {
        self.state.paused.load(Ordering::Relaxed)
    }

    pub fn toggle_pause(&mut self) {
        let paused = !self.paused();
        self.state.paused.store(paused, Ordering::Relaxed);
        self.command(serde_json::json!(["set_property", "pause", paused]));
    }

    pub fn seek(&mut self, delta_seconds: f64) {
        self.command(serde_json::json!(["seek", delta_seconds, "relative"]));
    }

    /// Stop playback and reap the child process.
    pub fn stop(&mut self) {
        if !self.exited {
            self.command(serde_json::json!(["quit"]));
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.exited = true;
        }
        self.state.quit.store(true, Ordering::Relaxed);
        self.cleanup_socket();
        #[cfg(unix)]
        if let Some(observer) = self.observer.take() {
            let _ = observer.join();
        }
    }

    pub fn progress(&self) -> f64 {
        let duration = self.duration();
        if duration <= 0.0 {
            0.0
        } else {
            (self.position() / duration).clamp(0.0, 1.0)
        }
    }

    /// Fire-and-forget IPC command: commands never wait for a reply, so a busy
    /// mpv can't stall the UI.
    fn command(&self, command: serde_json::Value) {
        if let Some(socket) = &self.socket {
            ipc_command(socket, command);
        }
    }

    fn cleanup_socket(&mut self) {
        if let Some(path) = &self.socket {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(unix)]
fn observe(socket: PathBuf, state: Arc<PlaybackState>) {
    use std::io::{ErrorKind, Read};
    use std::os::unix::net::UnixStream;

    while !state.quit.load(Ordering::Relaxed) {
        let Ok(mut stream) = UnixStream::connect(&socket) else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if stream
            .set_read_timeout(Some(Duration::from_millis(250)))
            .is_err()
        {
            return;
        }

        let subscriptions = [
            serde_json::json!({ "command": ["observe_property", 1, "time-pos"] }),
            serde_json::json!({ "command": ["observe_property", 2, "duration"] }),
            serde_json::json!({ "command": ["observe_property", 3, "pause"] }),
        ];
        let mut failed = false;
        for subscription in subscriptions {
            if writeln!(stream, "{subscription}").is_err() {
                failed = true;
                break;
            }
        }
        if failed {
            continue;
        }

        let mut pending = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            if state.quit.load(Ordering::Relaxed) {
                return;
            }
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    pending.extend_from_slice(&chunk[..read]);
                    let mut start = 0;
                    while let Some(offset) = pending[start..].iter().position(|&byte| byte == b'\n')
                    {
                        let end = start + offset;
                        if let Ok(line) = std::str::from_utf8(&pending[start..end]) {
                            handle_event(line, &state);
                        }
                        start = end + 1;
                    }
                    if start > 0 {
                        pending.drain(..start);
                    }
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        }
    }
}

#[cfg(unix)]
fn handle_event(line: &str, state: &PlaybackState) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
        return;
    };
    if value.get("event").and_then(|event| event.as_str()) != Some("property-change") {
        return;
    }
    let Some(data) = value.get("data") else {
        return;
    };
    match value.get("name").and_then(|name| name.as_str()) {
        Some("time-pos") => {
            if let Some(position) = data.as_f64() {
                state.position.store(position.to_bits(), Ordering::Relaxed);
            }
        }
        Some("duration") => {
            if let Some(duration) = data.as_f64() {
                state.duration.store(duration.to_bits(), Ordering::Relaxed);
            }
        }
        Some("pause") => {
            if let Some(paused) = data.as_bool() {
                state.paused.store(paused, Ordering::Relaxed);
            }
        }
        _ => {}
    }
}

#[cfg(not(unix))]
fn observe(_socket: PathBuf, _state: Arc<PlaybackState>) {}

#[cfg(unix)]
fn ipc_command(socket: &Path, command: serde_json::Value) {
    use std::os::unix::net::UnixStream;

    if let Ok(mut stream) = UnixStream::connect(socket) {
        let payload = serde_json::json!({ "command": command });
        let _ = writeln!(stream, "{payload}");
    }
}

#[cfg(not(unix))]
fn ipc_command(_socket: &Path, _command: serde_json::Value) {}

fn socket_path(sequence: u64) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        let path =
            std::env::temp_dir().join(format!("ani-tui-{}-{}.sock", std::process::id(), sequence));
        Some(path)
    }
    #[cfg(not(unix))]
    {
        let _ = sequence;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ani_rs::scrape::SearchItem;

    /// End-to-end check of the IPC observer: mpv must report a duration and an
    /// advancing position. Requires mpv; run with
    /// `cargo test -- --ignored tracks_progress_over_ipc`.
    #[test]
    #[ignore = "requires mpv"]
    fn tracks_progress_over_ipc() {
        let request = PlayRequest {
            // A synthetic source so the test needs no network or media files.
            url: "av://lavfi:testsrc=duration=8".to_string(),
            referrer: "https://example.com/".to_string(),
            sub_file: String::new(),
            display_title: "ani-tui test".to_string(),
            extra_flags: vec!["--vo=null".to_string(), "--ao=null".to_string()],
            context: PlayContext {
                item: SearchItem::default(),
                episode: "1".to_string(),
                episodes: vec![("1".to_string(), "1".to_string())],
                quality: "best".to_string(),
            },
        };
        let mpv = MpvCommand {
            program: "mpv".to_string(),
            prefix: Vec::new(),
        };

        let mut player = PlayerHandle::spawn(&mpv, &request, 424_242).expect("spawn mpv");
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut saw_progress = false;
        while std::time::Instant::now() < deadline {
            player.poll();
            if player.duration() > 0.0 && player.position() > 0.0 {
                saw_progress = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let duration = player.duration();
        let position = player.position();
        player.stop();

        assert!(
            saw_progress,
            "mpv never reported progress (duration {duration}, position {position})"
        );
    }
}
