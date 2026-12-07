//! Background workers.
//!
//! All network access happens off the UI thread. Two worker threads are used:
//! one for provider requests (search / episode list / stream resolution) and
//! one for poster download + decode + terminal-protocol encoding. Results are
//! delivered back to the UI over a single `mpsc` channel.

use ani_rs::scrape::{Scraper, SearchItem, Streams};
use ratatui::layout::Size;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::Protocol;
use ratatui_image::Resize;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;

/// Shared context needed to start playback once streams are resolved.
#[derive(Clone)]
pub struct PlayContext {
    pub item: SearchItem,
    pub episode: String,
    pub episodes: Vec<(String, String)>,
    pub quality: String,
}

impl PlayContext {
    /// The next or previous episode in the season, if any.
    pub fn neighbor(&self, forward: bool) -> Option<String> {
        let index = self
            .episodes
            .iter()
            .position(|(_, number)| number == &self.episode)?;
        if forward {
            self.episodes
                .get(index + 1)
                .map(|(_, number)| number.clone())
        } else if index == 0 {
            None
        } else {
            self.episodes
                .get(index - 1)
                .map(|(_, number)| number.clone())
        }
    }
}

pub enum NetJob {
    Search {
        generation: u64,
        query: String,
    },
    Episodes {
        anime_id: String,
    },
    Streams {
        context: Box<PlayContext>,
        mode: String,
    },
}

pub enum NetResult {
    Search {
        generation: u64,
        result: Result<Vec<SearchItem>, String>,
    },
    Episodes {
        anime_id: String,
        result: Result<Vec<(String, String)>, String>,
    },
    Streams {
        context: Box<PlayContext>,
        result: Result<Option<Box<Streams>>, String>,
    },
}

pub struct PosterJob {
    pub url: String,
    pub cells: Size,
}

pub enum JobResult {
    Net(Box<NetResult>),
    Poster {
        url: String,
        result: Result<Protocol, String>,
    },
    /// A queued poster request was superseded before it started.
    PosterSkipped {
        url: String,
    },
}

pub struct Jobs {
    net_tx: Sender<NetJob>,
    poster_tx: Sender<PosterJob>,
    rx: Receiver<JobResult>,
}

impl Jobs {
    pub fn spawn(scraper: Arc<Scraper>, picker: Option<Picker>, cache_dir: PathBuf) -> Self {
        let (net_tx, net_rx) = mpsc::channel::<NetJob>();
        let (poster_tx, poster_rx) = mpsc::channel::<PosterJob>();
        let (tx, rx) = mpsc::channel::<JobResult>();

        {
            let scraper = Arc::clone(&scraper);
            let tx = tx.clone();
            thread::Builder::new()
                .name("ani-tui-net".to_string())
                .spawn(move || net_worker(net_rx, tx, scraper))
                .expect("spawn network worker");
        }
        {
            let scraper = Arc::clone(&scraper);
            let tx = tx.clone();
            thread::Builder::new()
                .name("ani-tui-poster".to_string())
                .spawn(move || poster_worker(poster_rx, tx, scraper, picker, cache_dir))
                .expect("spawn poster worker");
        }

        Self {
            net_tx,
            poster_tx,
            rx,
        }
    }

    pub fn net(&self) -> &Sender<NetJob> {
        &self.net_tx
    }

    pub fn poster(&self) -> &Sender<PosterJob> {
        &self.poster_tx
    }

    pub fn try_recv(&self) -> Option<JobResult> {
        self.rx.try_recv().ok()
    }
}

fn net_worker(rx: Receiver<NetJob>, tx: Sender<JobResult>, scraper: Arc<Scraper>) {
    while let Ok(job) = rx.recv() {
        let result = match job {
            NetJob::Search { generation, query } => {
                let encoded = encode_query(&query);
                NetResult::Search {
                    generation,
                    result: scraper.try_search(&encoded),
                }
            }
            NetJob::Episodes { anime_id } => NetResult::Episodes {
                result: scraper.try_episodes(&anime_id),
                anime_id,
            },
            NetJob::Streams { context, mode } => {
                let result = scraper
                    .try_streams(&context.episodes, &context.episode, &mode)
                    .map(|streams| streams.map(Box::new));
                NetResult::Streams { context, result }
            }
        };
        if tx.send(JobResult::Net(Box::new(result))).is_err() {
            break;
        }
    }
}

fn poster_worker(
    rx: Receiver<PosterJob>,
    tx: Sender<JobResult>,
    scraper: Arc<Scraper>,
    picker: Option<Picker>,
    cache_dir: PathBuf,
) {
    while let Ok(job) = rx.recv() {
        let Some(picker) = picker.as_ref() else {
            continue;
        };

        // Only the most recent request is worth rendering. Tell the UI about
        // the superseded ones so it stops showing them as "loading".
        let mut job = job;
        while let Ok(next) = rx.try_recv() {
            if tx.send(JobResult::PosterSkipped { url: job.url }).is_err() {
                return;
            }
            job = next;
        }

        let result = load_poster(&scraper, picker, &cache_dir, &job);
        if tx
            .send(JobResult::Poster {
                url: job.url,
                result,
            })
            .is_err()
        {
            break;
        }
    }
}

fn load_poster(
    scraper: &Scraper,
    picker: &Picker,
    cache_dir: &Path,
    job: &PosterJob,
) -> Result<Protocol, String> {
    let path = cache_dir.join(cache_key(&job.url));

    if !path.exists() {
        let tmp = cache_dir.join(format!("{}.part", cache_key(&job.url)));
        let _ = std::fs::remove_file(&tmp);
        if !scraper.curl().download_to(&job.url, "", &tmp) {
            let _ = std::fs::remove_file(&tmp);
            return Err("poster download failed".to_string());
        }
        let size = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
        if size == 0 {
            let _ = std::fs::remove_file(&tmp);
            return Err("poster download was empty".to_string());
        }
        std::fs::rename(&tmp, &path).map_err(|err| format!("cache write failed: {err}"))?;
    }

    let image = image::ImageReader::open(&path)
        .map_err(|err| format!("open poster: {err}"))?
        .with_guessed_format()
        .map_err(|err| format!("read poster format: {err}"))?
        .decode()
        .map_err(|err| format!("decode poster: {err}"))?;

    picker
        .new_protocol(image, job.cells, Resize::Fit(None))
        .map_err(|err| format!("encode poster: {err}"))
}

/// Percent-encode a search query for the provider's `keyword` parameter.
/// Spaces become `+`, which hianime treats as spaces.
fn encode_query(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    for byte in query.bytes() {
        match byte {
            b' ' => out.push('+'),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// FNV-1a, so cached poster filenames stay stable across runs and toolchains.
fn cache_key(url: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in url.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}.img")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_queries() {
        assert_eq!(encode_query("one piece"), "one+piece");
        assert_eq!(encode_query("kimi no na wa"), "kimi+no+na+wa");
        assert_eq!(encode_query("86 & others"), "86+%26+others");
        assert_eq!(encode_query("fate/zero"), "fate%2Fzero");
    }

    #[test]
    fn cache_keys_are_stable() {
        assert_eq!(
            cache_key("https://cdn.example/a.jpg"),
            cache_key("https://cdn.example/a.jpg")
        );
        assert_ne!(
            cache_key("https://cdn.example/a.jpg"),
            cache_key("https://cdn.example/b.jpg")
        );
        assert_eq!(cache_key("x").len(), 20);
    }
}
