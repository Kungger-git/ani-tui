//! Application state and key handling.

use crate::config::Config;
use crate::jobs::{JobResult, Jobs, NetJob, NetResult, PlayContext, PosterJob};
use crate::player::{PlayRequest, PlayerHandle};
use ani_rs::scrape::{SearchItem, Streams};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Size;
use ratatui::widgets::ListState;
use ratatui_image::protocol::Protocol;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

pub const POSTER_WIDTH: u16 = 30;
pub const POSTER_HEIGHT: u16 = 18;
pub const DEFAULT_EPISODE_COLS: usize = 8;

pub fn poster_cells() -> Size {
    Size::new(POSTER_WIDTH, POSTER_HEIGHT)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Browse,
    Detail,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Search,
    Results,
    Episodes,
    Goto,
}

#[derive(Clone)]
pub struct PostPlay {
    pub context: PlayContext,
}

pub enum Overlay {
    Help,
    PostPlay(Box<PostPlay>),
}

pub struct Toast {
    pub message: String,
    pub created: Instant,
}

pub struct DetailView {
    pub item: SearchItem,
    pub episodes: Option<Vec<(String, String)>>,
    pub selected: usize,
    pub cols: usize,
    pub loading: bool,
    pub error: Option<String>,
    pub watched_ep: Option<String>,
}

impl DetailView {
    fn new(item: SearchItem, watched_ep: Option<String>) -> Self {
        Self {
            item,
            episodes: None,
            selected: 0,
            cols: DEFAULT_EPISODE_COLS,
            loading: true,
            error: None,
            watched_ep,
        }
    }

    pub fn row(&self) -> usize {
        self.selected / self.cols.max(1)
    }
}

pub struct App {
    pub cfg: Config,
    pub screen: Screen,
    pub focus: Focus,
    pub query: String,
    pub results: Vec<SearchItem>,
    pub selected: usize,
    pub list_state: ListState,
    pub episode_state: ListState,
    pub searching: bool,
    pub search_generation: u64,
    pub detail: Option<DetailView>,
    pub goto: String,
    pub playing: Option<PlayerHandle>,
    pub overlay: Option<Overlay>,
    pub toast: Option<Toast>,
    pub poster_cache: HashMap<String, Protocol>,
    poster_order: VecDeque<String>,
    poster_loading: HashSet<String>,
    poster_failed: HashSet<String>,
    pub frame: u64,
    pub should_quit: bool,
    pub loading_play: bool,
    socket_sequence: u64,
}

impl App {
    pub fn new(cfg: Config) -> Self {
        let mut list_state = ListState::default();
        list_state.select(None);
        let mut episode_state = ListState::default();
        episode_state.select(None);
        Self {
            cfg,
            screen: Screen::Browse,
            focus: Focus::Search,
            query: String::new(),
            results: Vec::new(),
            selected: 0,
            list_state,
            episode_state,
            searching: false,
            search_generation: 0,
            detail: None,
            goto: String::new(),
            playing: None,
            overlay: None,
            toast: None,
            poster_cache: HashMap::new(),
            poster_order: VecDeque::new(),
            poster_loading: HashSet::new(),
            poster_failed: HashSet::new(),
            frame: 0,
            should_quit: false,
            loading_play: false,
            socket_sequence: 0,
        }
    }

    /// Kick off the search passed on the command line, if any.
    pub fn start(&mut self, jobs: &Jobs) {
        if self.cfg.initial_query.is_empty() {
            self.focus = Focus::Search;
            return;
        }
        self.query = self.cfg.initial_query.clone();
        self.start_search(jobs);
    }

    // ---------------------------------------------------------------- search

    fn start_search(&mut self, jobs: &Jobs) {
        let query = self.query.trim().to_string();
        if query.is_empty() {
            self.notify("Type something to search for");
            return;
        }
        self.search_generation = self.search_generation.wrapping_add(1);
        self.searching = true;
        self.results.clear();
        self.selected = 0;
        self.list_state.select(None);
        self.poster_failed.clear();
        self.focus = Focus::Results;
        if jobs
            .net()
            .send(NetJob::Search {
                generation: self.search_generation,
                query,
            })
            .is_err()
        {
            self.searching = false;
            self.notify("Search worker stopped");
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.results.is_empty() {
            return;
        }
        let last = self.results.len() as isize - 1;
        let next = (self.selected as isize + delta).clamp(0, last);
        self.selected = next as usize;
        self.list_state.select(Some(self.selected));
    }

    fn set_selection(&mut self, index: usize) {
        if self.results.is_empty() {
            return;
        }
        self.selected = index.min(self.results.len() - 1);
        self.list_state.select(Some(self.selected));
    }

    fn open_selected(&mut self, jobs: &Jobs) {
        let Some(item) = self.results.get(self.selected).cloned() else {
            return;
        };
        self.open_detail_from(item, jobs);
    }

    fn open_detail_from(&mut self, item: SearchItem, jobs: &Jobs) {
        let watched = self.cfg.history.get(&item.id).cloned();
        self.detail = Some(DetailView::new(item.clone(), watched));
        self.screen = Screen::Detail;
        self.focus = Focus::Episodes;
        self.episode_state.select(None);
        if jobs
            .net()
            .send(NetJob::Episodes { anime_id: item.id })
            .is_err()
        {
            if let Some(detail) = self.detail.as_mut() {
                detail.loading = false;
                detail.error = Some("Worker stopped".to_string());
            }
        }
    }

    // -------------------------------------------------------------- episodes

    fn move_episode(&mut self, delta: isize) {
        let Some(detail) = self.detail.as_mut() else {
            return;
        };
        let Some(episodes) = &detail.episodes else {
            return;
        };
        if episodes.is_empty() {
            return;
        }
        let last = episodes.len() as isize - 1;
        detail.selected = (detail.selected as isize + delta).clamp(0, last) as usize;
        self.episode_state.select(Some(detail.row()));
    }

    fn set_episode(&mut self, index: usize) {
        let Some(detail) = self.detail.as_mut() else {
            return;
        };
        let Some(episodes) = &detail.episodes else {
            return;
        };
        if episodes.is_empty() {
            return;
        }
        detail.selected = index.min(episodes.len() - 1);
        self.episode_state.select(Some(detail.row()));
    }

    fn goto_episode(&mut self) {
        let needle = self.goto.trim().to_string();
        self.focus = Focus::Episodes;
        if needle.is_empty() {
            return;
        }
        let Some(detail) = self.detail.as_ref() else {
            return;
        };
        let Some(episodes) = &detail.episodes else {
            return;
        };
        let found = episodes
            .iter()
            .position(|(_, number)| number == &needle)
            .or_else(|| {
                episodes
                    .iter()
                    .position(|(_, number)| number.starts_with(&needle))
            });
        if let Some(index) = found {
            self.set_episode(index);
        } else {
            self.notify(format!("Episode {needle} not found"));
        }
    }

    // -------------------------------------------------------------- playback

    fn play_selected(&mut self, jobs: &Jobs) {
        let Some(detail) = self.detail.as_ref() else {
            return;
        };
        let Some(episodes) = detail.episodes.as_ref() else {
            self.notify("Episodes are still loading");
            return;
        };
        let Some((_, episode)) = episodes.get(detail.selected) else {
            return;
        };
        let context = PlayContext {
            item: detail.item.clone(),
            episode: episode.clone(),
            episodes: episodes.clone(),
            quality: self.cfg.quality.clone(),
        };
        self.request_streams(context, jobs);
    }

    fn request_streams(&mut self, context: PlayContext, jobs: &Jobs) {
        self.loading_play = true;
        let mode = self.cfg.mode.as_str().to_string();
        if jobs
            .net()
            .send(NetJob::Streams {
                context: Box::new(context),
                mode,
            })
            .is_err()
        {
            self.loading_play = false;
            self.notify("Worker stopped");
        }
    }

    fn play_neighbor(&mut self, forward: bool, jobs: &Jobs) {
        let Some(playing) = self.playing.as_ref() else {
            return;
        };
        let Some(next) = playing.context.neighbor(forward) else {
            self.notify(if forward {
                "No next episode"
            } else {
                "No previous episode"
            });
            return;
        };
        let mut context = playing.context.clone();
        context.episode = next;
        self.request_streams(context, jobs);
    }

    fn launch_player(&mut self, context: PlayContext, streams: Streams) {
        let Some(url) = choose_link(&streams.links, &context.quality) else {
            self.loading_play = false;
            self.notify("No playable link found");
            return;
        };

        if let Some(mut previous) = self.playing.take() {
            previous.stop();
        }

        let display_title = format!("{} Episode {}", context.item.title, context.episode);
        let request = PlayRequest {
            url,
            referrer: streams.refr,
            sub_file: streams.sub_link,
            display_title,
            extra_flags: self.cfg.player_flags.clone(),
            context: context.clone(),
        };
        self.socket_sequence = self.socket_sequence.wrapping_add(1);
        match PlayerHandle::spawn(&self.cfg.mpv, &request, self.socket_sequence) {
            Ok(handle) => {
                self.cfg
                    .remember(&context.item.id, &context.item.title, &context.episode);
                self.playing = Some(handle);
                self.loading_play = false;
                self.notify(format!(
                    "Playing {} E{}",
                    context.item.title, context.episode
                ));
            }
            Err(error) => {
                self.loading_play = false;
                self.notify(format!("Could not start mpv: {error:#}"));
            }
        }
    }

    fn toggle_pause(&mut self) {
        if let Some(player) = self.playing.as_mut() {
            player.toggle_pause();
        }
    }

    fn seek(&mut self, delta: f64) {
        if let Some(player) = self.playing.as_mut() {
            player.seek(delta);
        }
    }

    fn stop_player(&mut self) {
        if let Some(mut player) = self.playing.take() {
            player.stop();
            self.notify("Playback stopped");
        }
    }

    // ----------------------------------------------------------------- input

    pub fn on_key(&mut self, key: KeyEvent, jobs: &Jobs) {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if matches!(key.code, KeyCode::Char('c')) {
                self.should_quit = true;
            }
            return;
        }

        if self.overlay.is_some() {
            self.on_overlay_key(key, jobs);
            return;
        }

        match self.screen {
            Screen::Browse => self.on_browse_key(key, jobs),
            Screen::Detail => self.on_detail_key(key, jobs),
        }
    }

    fn on_browse_key(&mut self, key: KeyEvent, jobs: &Jobs) {
        if self.focus == Focus::Search {
            match key.code {
                KeyCode::Char(character) => self.query.push(character),
                KeyCode::Backspace => {
                    self.query.pop();
                }
                KeyCode::Enter => self.start_search(jobs),
                KeyCode::Esc => {
                    self.focus = Focus::Results;
                    self.list_state.select(if self.results.is_empty() {
                        None
                    } else {
                        Some(self.selected)
                    });
                }
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('/') | KeyCode::Char('i') => self.focus = Focus::Search,
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::Char('g') => self.set_selection(0),
            KeyCode::Char('G') => self.set_selection(self.results.len().saturating_sub(1)),
            KeyCode::Enter => self.open_selected(jobs),
            KeyCode::Char('d') => self.toggle_mode(),
            KeyCode::Char('r') => self.start_search(jobs),
            KeyCode::Char('?') => self.overlay = Some(Overlay::Help),
            KeyCode::Char(' ') => self.toggle_pause(),
            KeyCode::Char('[') => self.seek(-10.0),
            KeyCode::Char(']') => self.seek(10.0),
            KeyCode::Char('n') => {
                if self.playing.is_some() {
                    self.play_neighbor(true, jobs);
                }
            }
            KeyCode::Char('p') => {
                if self.playing.is_some() {
                    self.play_neighbor(false, jobs);
                }
            }
            KeyCode::Char('x') => self.stop_player(),
            _ => {}
        }
    }

    fn on_detail_key(&mut self, key: KeyEvent, jobs: &Jobs) {
        if self.focus == Focus::Goto {
            match key.code {
                KeyCode::Char(character) if character.is_ascii_digit() || character == '.' => {
                    self.goto.push(character);
                }
                KeyCode::Backspace => {
                    self.goto.pop();
                }
                KeyCode::Enter => self.goto_episode(),
                KeyCode::Esc => self.focus = Focus::Episodes,
                _ => {}
            }
            return;
        }

        let cols = self
            .detail
            .as_ref()
            .map(|detail| detail.cols.max(1))
            .unwrap_or(DEFAULT_EPISODE_COLS);

        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => {
                self.screen = Screen::Browse;
                self.focus = Focus::Results;
            }
            KeyCode::Char('?') => self.overlay = Some(Overlay::Help),
            KeyCode::Char('d') => self.toggle_mode(),
            KeyCode::Char('/') => {
                self.goto.clear();
                self.focus = Focus::Goto;
            }
            KeyCode::Down | KeyCode::Char('j') => self.move_episode(cols as isize),
            KeyCode::Up | KeyCode::Char('k') => self.move_episode(-(cols as isize)),
            KeyCode::Right | KeyCode::Char('l') => self.move_episode(1),
            KeyCode::Left | KeyCode::Char('h') => self.move_episode(-1),
            KeyCode::PageDown => self.move_episode((cols * 5) as isize),
            KeyCode::PageUp => self.move_episode(-((cols * 5) as isize)),
            KeyCode::Char('g') => self.set_episode(0),
            KeyCode::Char('G') => {
                let last = self
                    .detail
                    .as_ref()
                    .and_then(|detail| detail.episodes.as_ref())
                    .map(|episodes| episodes.len().saturating_sub(1))
                    .unwrap_or(0);
                self.set_episode(last);
            }
            KeyCode::Enter => self.play_selected(jobs),
            KeyCode::Char(' ') => self.toggle_pause(),
            KeyCode::Char('[') => self.seek(-10.0),
            KeyCode::Char(']') => self.seek(10.0),
            KeyCode::Char('n') => {
                if self.playing.is_some() {
                    self.play_neighbor(true, jobs);
                } else {
                    self.move_episode(1);
                }
            }
            KeyCode::Char('p') => {
                if self.playing.is_some() {
                    self.play_neighbor(false, jobs);
                } else {
                    self.move_episode(-1);
                }
            }
            KeyCode::Char('x') => self.stop_player(),
            _ => {}
        }
    }

    fn on_overlay_key(&mut self, key: KeyEvent, jobs: &Jobs) {
        let Some(overlay) = self.overlay.as_ref() else {
            return;
        };
        match overlay {
            Overlay::Help => self.overlay = None,
            Overlay::PostPlay(post) => {
                let post = post.clone();
                match key.code {
                    KeyCode::Char('n') => {
                        self.overlay = None;
                        let mut context = post.context;
                        match context.neighbor(true) {
                            Some(episode) => {
                                context.episode = episode;
                                self.request_streams(context, jobs);
                            }
                            None => self.notify("No next episode"),
                        }
                    }
                    KeyCode::Char('p') => {
                        self.overlay = None;
                        let mut context = post.context;
                        match context.neighbor(false) {
                            Some(episode) => {
                                context.episode = episode;
                                self.request_streams(context, jobs);
                            }
                            None => self.notify("No previous episode"),
                        }
                    }
                    KeyCode::Char('r') => {
                        self.overlay = None;
                        self.request_streams(post.context, jobs);
                    }
                    KeyCode::Char('e') => {
                        self.overlay = None;
                        let item = post.context.item;
                        self.open_detail_from(item, jobs);
                    }
                    KeyCode::Char('/') => {
                        self.overlay = None;
                        self.screen = Screen::Browse;
                        self.focus = Focus::Search;
                    }
                    KeyCode::Esc | KeyCode::Char('q') => self.overlay = None,
                    _ => {}
                }
            }
        }
    }

    fn toggle_mode(&mut self) {
        self.cfg.mode = self.cfg.mode.toggled();
        self.notify(format!(
            "{} mode — replays use this mode",
            self.cfg.mode.label()
        ));
    }

    // --------------------------------------------------------------- results

    pub fn handle_result(&mut self, result: JobResult) {
        match result {
            JobResult::Net(net) => self.handle_net(*net),
            JobResult::Poster { url, result } => self.handle_poster(url, result),
            JobResult::PosterSkipped { url } => {
                self.poster_loading.remove(&url);
            }
        }
    }

    fn handle_net(&mut self, result: NetResult) {
        match result {
            NetResult::Search { generation, result } => {
                if generation != self.search_generation {
                    return;
                }
                self.searching = false;
                match result {
                    Ok(items) => {
                        self.results = items;
                        self.selected = 0;
                        self.list_state.select(if self.results.is_empty() {
                            None
                        } else {
                            Some(0)
                        });
                        if self.results.is_empty() {
                            self.notify("No results found");
                        }
                    }
                    Err(message) => self.notify(message),
                }
            }
            NetResult::Episodes { anime_id, result } => {
                let mut failure = None;
                if let Some(detail) = self.detail.as_mut() {
                    if detail.item.id == anime_id {
                        detail.loading = false;
                        match result {
                            Ok(episodes) => {
                                if episodes.is_empty() {
                                    let message = "No episodes found".to_string();
                                    detail.error = Some(message.clone());
                                    failure = Some(message);
                                } else {
                                    let start = detail
                                        .watched_ep
                                        .as_ref()
                                        .and_then(|watched| {
                                            episodes
                                                .iter()
                                                .position(|(_, number)| number == watched)
                                                .map(|index| index + 1)
                                        })
                                        .unwrap_or(0)
                                        .min(episodes.len() - 1);
                                    detail.selected = start;
                                    detail.episodes = Some(episodes);
                                }
                            }
                            Err(message) => {
                                detail.error = Some(message.clone());
                                failure = Some(message);
                            }
                        }
                    }
                }
                if let Some(detail) = self.detail.as_ref() {
                    self.episode_state.select(Some(detail.row()));
                }
                if let Some(message) = failure {
                    self.notify(message);
                }
            }
            NetResult::Streams { context, result } => {
                self.loading_play = false;
                match result {
                    Ok(Some(streams)) => self.launch_player(*context, *streams),
                    Ok(None) => self.notify(format!(
                        "No sources found for episode {} ({})",
                        context.episode,
                        self.cfg.mode.label().to_lowercase()
                    )),
                    Err(message) => self.notify(message),
                }
            }
        }
    }

    fn handle_poster(&mut self, url: String, result: Result<Protocol, String>) {
        self.poster_loading.remove(&url);
        match result {
            Ok(protocol) => {
                self.poster_order.retain(|existing| existing != &url);
                self.poster_cache.insert(url.clone(), protocol);
                self.poster_order.push_back(url);
                while self.poster_order.len() > 24 {
                    if let Some(old) = self.poster_order.pop_front() {
                        self.poster_cache.remove(&old);
                    }
                }
            }
            Err(_) => {
                self.poster_failed.insert(url);
            }
        }
    }

    // --------------------------------------------------------------- posters

    pub fn current_poster_url(&self) -> Option<String> {
        let url = match self.screen {
            Screen::Browse => self
                .results
                .get(self.selected)
                .map(|item| item.poster.as_str()),
            Screen::Detail => self
                .detail
                .as_ref()
                .map(|detail| detail.item.poster.as_str()),
        }?;
        if url.is_empty() {
            None
        } else {
            Some(url.to_string())
        }
    }

    pub fn after_draw(&mut self, jobs: &Jobs) {
        if self.cfg.no_images {
            return;
        }
        let Some(url) = self.current_poster_url() else {
            return;
        };

        // Queue neighbours first and the selection last: the poster worker
        // keeps only the newest queued request, so the visible poster always
        // wins over speculative prefetching.
        let mut urls = Vec::new();
        if self.screen == Screen::Browse && !self.results.is_empty() {
            if self.selected + 1 < self.results.len() {
                urls.push(self.results[self.selected + 1].poster.clone());
            }
            if self.selected > 0 {
                urls.push(self.results[self.selected - 1].poster.clone());
            }
        }
        urls.push(url);

        for url in urls {
            self.ensure_poster(&url, jobs);
        }
    }

    fn ensure_poster(&mut self, url: &str, jobs: &Jobs) {
        if url.is_empty()
            || self.poster_cache.contains_key(url)
            || self.poster_loading.contains(url)
            || self.poster_failed.contains(url)
        {
            return;
        }
        self.poster_loading.insert(url.to_string());
        if jobs
            .poster()
            .send(PosterJob {
                url: url.to_string(),
                cells: poster_cells(),
            })
            .is_err()
        {
            self.poster_loading.remove(url);
        }
    }

    pub fn poster(&self, url: &str) -> Option<&Protocol> {
        self.poster_cache.get(url)
    }

    pub fn poster_hint(&self, url: &str) -> &'static str {
        if self.poster_failed.contains(url) {
            "Poster unavailable"
        } else {
            "Loading poster…"
        }
    }

    // ------------------------------------------------------------------ tick

    pub fn tick(&mut self) {
        self.frame = self.frame.wrapping_add(1);

        let mut finished = None;
        if let Some(player) = self.playing.as_mut() {
            player.poll();
            if player.is_exited() {
                finished = Some(player.context.clone());
            }
        }
        if let Some(context) = finished {
            self.playing = None;
            self.overlay = Some(Overlay::PostPlay(Box::new(PostPlay { context })));
        }

        if let Some(toast) = &self.toast {
            if toast.created.elapsed() > Duration::from_secs(5) {
                self.toast = None;
            }
        }
    }

    pub fn notify(&mut self, message: impl Into<String>) {
        self.toast = Some(Toast {
            message: message.into(),
            created: Instant::now(),
        });
    }
}

/// Pick a stream link for the configured quality without printing a warning
/// (the shared `select_quality` writes to stderr, which would corrupt the TUI).
fn choose_link(links: &[String], quality: &str) -> Option<String> {
    let chosen = match quality {
        "best" => links.first(),
        "worst" => links.iter().rfind(|line| has_numeric_quality(line)),
        other => links.iter().find(|line| line.contains(other)),
    }
    .or_else(|| links.first())?;
    let (_, url) = chosen.split_once('>')?;
    let url = url.trim();
    if url.is_empty() {
        None
    } else {
        Some(url.to_string())
    }
}

fn has_numeric_quality(line: &str) -> bool {
    let quality = line.split('>').next().unwrap_or("").trim();
    let digits: String = quality
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    (3..=4).contains(&digits.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_best_worst_and_resolution() {
        let links = vec![
            "1080p >https://h/1080.m3u8".to_string(),
            "720p >https://h/720.m3u8".to_string(),
            "360p >https://h/360.m3u8".to_string(),
        ];
        assert_eq!(choose_link(&links, "best").unwrap(), "https://h/1080.m3u8");
        assert_eq!(choose_link(&links, "worst").unwrap(), "https://h/360.m3u8");
        assert_eq!(choose_link(&links, "720").unwrap(), "https://h/720.m3u8");
        assert_eq!(choose_link(&[], "best"), None);
    }

    #[test]
    fn context_neighbors_respect_bounds() {
        let context = PlayContext {
            item: SearchItem::default(),
            episode: "2".to_string(),
            episodes: vec![
                ("1".to_string(), "1".to_string()),
                ("2".to_string(), "2".to_string()),
                ("3".to_string(), "3".to_string()),
            ],
            quality: "best".to_string(),
        };
        assert_eq!(context.neighbor(true).as_deref(), Some("3"));
        assert_eq!(context.neighbor(false).as_deref(), Some("1"));

        let first = PlayContext {
            episode: "1".to_string(),
            ..context
        };
        assert_eq!(first.neighbor(false), None);
    }
}
