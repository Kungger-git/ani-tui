//! ani-tui: browse and watch anime from the terminal.

mod app;
mod config;
mod jobs;
mod player;
mod ui;

use ani_rs::config::AGENT;
use ani_rs::http::Curl;
use ani_rs::scrape::Scraper;
use anyhow::Result;
use app::App;
use config::{Config, ProtocolArg};
use crossterm::event::{self, Event, KeyEventKind};
use jobs::Jobs;
use ratatui_image::picker::{Picker, ProtocolType};
use std::sync::Arc;
use std::time::Duration;

fn main() -> Result<()> {
    let config = Config::load()?;

    let curl = Curl::new(
        config.curl_exe.clone(),
        AGENT.to_string(),
        config.cipher_flags.clone(),
    );
    let scraper = Arc::new(Scraper::new(curl));

    let cache_dir = config.cache_dir.clone();
    let protocol = config.protocol;
    let no_images = config.no_images;

    let mut terminal = ratatui::init();
    let picker = if no_images {
        None
    } else {
        build_picker(protocol)
    };
    let jobs = Jobs::spawn(scraper, picker, cache_dir);

    let mut app = App::new(config);
    app.start(&jobs);

    let result = run(&mut terminal, &mut app, &jobs);
    ratatui::restore();
    result
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut App, jobs: &Jobs) -> Result<()> {
    loop {
        while let Some(result) = jobs.try_recv() {
            app.handle_result(result);
        }

        app.tick();
        terminal.draw(|frame| ui::render(frame, app))?;
        app.after_draw(jobs);

        if app.should_quit {
            break;
        }

        if event::poll(Duration::from_millis(120))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    app.on_key(key, jobs);
                }
            }
        }
    }
    Ok(())
}

fn build_picker(protocol: ProtocolArg) -> Option<Picker> {
    match protocol {
        ProtocolArg::None => None,
        ProtocolArg::Halfblocks => Some(Picker::halfblocks()),
        explicit => {
            let mut picker = Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks());
            match explicit {
                ProtocolArg::Kitty => picker.set_protocol_type(ProtocolType::Kitty),
                ProtocolArg::Sixel => picker.set_protocol_type(ProtocolType::Sixel),
                ProtocolArg::Iterm2 => picker.set_protocol_type(ProtocolType::Iterm2),
                _ => {}
            }
            Some(picker)
        }
    }
}
