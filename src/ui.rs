//! Rendering.

use crate::app::{App, Focus, Overlay, Screen};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Clear, List, Paragraph, Wrap};
use ratatui::Frame;
use ratatui_image::Image;

const ACCENT: Color = Color::Cyan;
const MUTED: Color = Color::DarkGray;
const ERROR: Color = Color::LightRed;
const HIGHLIGHT_BG: Color = Color::Rgb(28, 40, 52);
const CELL_WIDTH: usize = 7;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn render(f: &mut Frame, app: &mut App) {
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(5),
        Constraint::Length(1),
    ])
    .split(f.area());

    render_top(f, chunks[0], app);
    match app.screen {
        Screen::Browse => render_browse_body(f, chunks[1], app),
        Screen::Detail => render_detail_body(f, chunks[1], app),
    }
    render_footer(f, chunks[2], app);

    if app.overlay.is_some() {
        render_overlay(f, app);
    }
    render_toast(f, app);
}

// ------------------------------------------------------------------- header

fn render_top(f: &mut Frame, area: Rect, app: &App) {
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).split(area);

    let status = if app.searching {
        format!("{} searching", spinner(app.frame))
    } else if app.loading_play {
        format!("{} resolving streams", spinner(app.frame))
    } else if app.screen == Screen::Detail {
        match &app.detail {
            Some(detail) if detail.loading => format!("{} loading episodes", spinner(app.frame)),
            Some(detail) => match &detail.episodes {
                Some(episodes) => format!("{} episodes", episodes.len()),
                None => String::new(),
            },
            None => String::new(),
        }
    } else if app.results.is_empty() {
        String::new()
    } else {
        format!("{} results", app.results.len())
    };

    let title = Line::from(vec![
        Span::styled(
            " ani-tui ",
            Style::new()
                .fg(Color::Black)
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(
            app.cfg.mode.label(),
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" · "),
        Span::styled(app.cfg.quality.clone(), Style::new().fg(Color::Yellow)),
        Span::raw("   "),
        Span::styled(status, Style::new().fg(MUTED)),
    ]);
    f.render_widget(Paragraph::new(title), rows[0]);

    let second = match app.screen {
        Screen::Browse => {
            let focused = app.focus == Focus::Search;
            let cursor = if focused { "█" } else { "" };
            let mut spans = vec![
                Span::styled(" Search: ", Style::new().fg(ACCENT)),
                Span::styled(app.query.clone(), Style::new().fg(Color::White)),
                Span::styled(cursor, Style::new().fg(ACCENT)),
            ];
            if app.query.is_empty() && !focused {
                spans.push(Span::styled("  press / to search", Style::new().fg(MUTED)));
            }
            Line::from(spans)
        }
        Screen::Detail => {
            if app.focus == Focus::Goto {
                Line::from(vec![
                    Span::styled(" Jump to episode: ", Style::new().fg(ACCENT)),
                    Span::styled(app.goto.clone(), Style::new().fg(Color::White)),
                    Span::styled("█", Style::new().fg(ACCENT)),
                ])
            } else {
                let mut spans = vec![Span::styled(" ", Style::new())];
                if let Some(detail) = &app.detail {
                    spans.push(Span::styled(
                        detail.item.title.clone(),
                        Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
                    ));
                    let mut meta = Vec::new();
                    if !detail.item.kind.is_empty() {
                        meta.push(detail.item.kind.clone());
                    }
                    if !detail.item.duration.is_empty() {
                        meta.push(detail.item.duration.clone());
                    }
                    meta.push(app.cfg.mode.label().to_string());
                    spans.push(Span::raw("  "));
                    spans.push(Span::styled(meta.join(" · "), Style::new().fg(MUTED)));
                }
                Line::from(spans)
            }
        }
    };
    f.render_widget(Paragraph::new(second), rows[1]);
}

// ------------------------------------------------------------------- browse

fn render_browse_body(f: &mut Frame, area: Rect, app: &mut App) {
    let chunks =
        Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)]).split(area);
    render_results(f, chunks[0], app);
    render_preview(f, chunks[1], app);
}

fn render_results(f: &mut Frame, area: Rect, app: &mut App) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(MUTED))
        .title(Span::styled(" Results ", Style::new().fg(ACCENT)));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if app.results.is_empty() {
        let message = if app.searching {
            format!("{} Searching…", spinner(app.frame))
        } else if app.query.is_empty() {
            "Type a title in the search bar above".to_string()
        } else {
            "No results".to_string()
        };
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(message, Style::new().fg(MUTED))))
                .alignment(Alignment::Center),
            vertical_center(inner),
        );
        return;
    }

    let rows: Vec<ratatui::widgets::ListItem<'_>> = app
        .results
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let mut spans = vec![Span::styled(
                format!("{:>2} ", index + 1),
                Style::new().fg(MUTED),
            )];
            spans.push(Span::styled(
                item.title.clone(),
                Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
            ));
            if !item.kind.is_empty() {
                spans.push(Span::raw("  "));
                spans.push(Span::styled(item.kind.clone(), Style::new().fg(ACCENT)));
            }
            if !item.duration.is_empty() {
                spans.push(Span::styled(
                    format!(" {}", item.duration),
                    Style::new().fg(MUTED),
                ));
            }
            ratatui::widgets::ListItem::new(Line::from(spans))
        })
        .collect();

    let list = List::new(rows)
        .highlight_style(
            Style::new()
                .bg(HIGHLIGHT_BG)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");
    f.render_stateful_widget(list, inner, &mut app.list_state);
}

fn render_preview(f: &mut Frame, area: Rect, app: &mut App) {
    let chunks = Layout::vertical([Constraint::Min(8), Constraint::Min(5)]).split(area);

    let poster_block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(MUTED))
        .title(Span::styled(" Preview ", Style::new().fg(ACCENT)));
    let inner = poster_block.inner(chunks[0]);
    f.render_widget(poster_block, chunks[0]);

    let url = app.current_poster_url();
    render_poster(f, inner, app, url.as_deref());

    let item = app.results.get(app.selected).cloned();
    let mut lines = Vec::new();
    if let Some(item) = item {
        lines.push(Line::from(Span::styled(
            item.title,
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
        )));
        let mut meta = Vec::new();
        if !item.kind.is_empty() {
            meta.push(item.kind);
        }
        if !item.duration.is_empty() {
            meta.push(item.duration);
        }
        if !meta.is_empty() {
            lines.push(Line::from(Span::styled(
                meta.join(" · "),
                Style::new().fg(MUTED),
            )));
        }
        if !item.description.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                item.description,
                Style::new().fg(Color::Gray),
            )));
        }
    } else {
        lines.push(Line::from(Span::styled(
            "No selection",
            Style::new().fg(MUTED),
        )));
    }

    f.render_widget(
        Paragraph::new(Text::from(lines)).wrap(Wrap { trim: true }),
        chunks[1],
    );
}

fn render_poster(f: &mut Frame, area: Rect, app: &App, url: Option<&str>) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let Some(url) = url else {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "No poster",
                Style::new().fg(MUTED),
            )))
            .alignment(Alignment::Center),
            vertical_center(area),
        );
        return;
    };

    if let Some(protocol) = app.poster(url) {
        let size = protocol.size();
        let width = size.width.min(area.width);
        let height = size.height.min(area.height);
        if width > 0 && height > 0 {
            let rect = Rect {
                x: area.x + (area.width - width) / 2,
                y: area.y + (area.height - height) / 2,
                width,
                height,
            };
            f.render_widget(Image::new(protocol).allow_clipping(true), rect);
            return;
        }
    }

    let message = if app.poster_hint(url) == "Poster unavailable" {
        "Poster unavailable".to_string()
    } else {
        format!("{} Loading poster…", spinner(app.frame))
    };
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(message, Style::new().fg(MUTED))))
            .alignment(Alignment::Center),
        vertical_center(area),
    );
}

// ------------------------------------------------------------------- detail

fn render_detail_body(f: &mut Frame, area: Rect, app: &mut App) {
    let chunks =
        Layout::horizontal([Constraint::Percentage(38), Constraint::Percentage(62)]).split(area);
    render_detail_about(f, chunks[0], app);
    render_episodes(f, chunks[1], app);
}

fn render_detail_about(f: &mut Frame, area: Rect, app: &mut App) {
    let chunks = Layout::vertical([Constraint::Min(8), Constraint::Min(4)]).split(area);

    let poster_block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(MUTED))
        .title(Span::styled(" Poster ", Style::new().fg(ACCENT)));
    let inner = poster_block.inner(chunks[0]);
    f.render_widget(poster_block, chunks[0]);

    let url = app.current_poster_url();
    render_poster(f, inner, app, url.as_deref());

    let description = app
        .detail
        .as_ref()
        .map(|detail| detail.item.description.clone())
        .unwrap_or_default();
    let about = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(MUTED))
        .title(Span::styled(" Synopsis ", Style::new().fg(ACCENT)));
    let inner = about.inner(chunks[1]);
    f.render_widget(about, chunks[1]);
    let text = if description.is_empty() {
        "No synopsis available.".to_string()
    } else {
        description
    };
    f.render_widget(
        Paragraph::new(Span::styled(text, Style::new().fg(Color::Gray))).wrap(Wrap { trim: true }),
        inner,
    );
}

fn render_episodes(f: &mut Frame, area: Rect, app: &mut App) {
    let episodes_len = app
        .detail
        .as_ref()
        .and_then(|detail| detail.episodes.as_ref())
        .map(|episodes| episodes.len())
        .unwrap_or(0);
    let title = if episodes_len > 0 {
        format!(" Episodes ({episodes_len}) ")
    } else {
        " Episodes ".to_string()
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(MUTED))
        .title(Span::styled(title, Style::new().fg(ACCENT)));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if let Some(detail) = app.detail.as_ref() {
        if detail.loading {
            f.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    format!("{} Loading episodes…", spinner(app.frame)),
                    Style::new().fg(MUTED),
                )))
                .alignment(Alignment::Center),
                vertical_center(inner),
            );
            return;
        }
        if let Some(error) = &detail.error {
            f.render_widget(
                Paragraph::new(Span::styled(error.clone(), Style::new().fg(ERROR)))
                    .wrap(Wrap { trim: true }),
                inner,
            );
            return;
        }
    }

    let cols = ((inner.width as usize) / CELL_WIDTH).clamp(1, 12);
    let (rows, selected_row) = {
        let Some(detail) = app.detail.as_mut() else {
            return;
        };
        detail.cols = cols;
        let Some(episodes) = detail.episodes.as_ref() else {
            return;
        };
        let watched_index = detail
            .watched_ep
            .as_ref()
            .and_then(|watched| episodes.iter().position(|(_, number)| number == watched));

        let rows: Vec<ratatui::widgets::ListItem<'_>> = episodes
            .chunks(cols)
            .enumerate()
            .map(|(row, chunk)| {
                let mut spans = Vec::new();
                for (column, (_, number)) in chunk.iter().enumerate() {
                    let index = row * cols + column;
                    let label = format!(" {:>5} ", number);
                    let style = if index == detail.selected {
                        Style::new()
                            .fg(Color::Black)
                            .bg(ACCENT)
                            .add_modifier(Modifier::BOLD)
                    } else if watched_index.map(|w| index <= w).unwrap_or(false) {
                        Style::new().fg(MUTED)
                    } else {
                        Style::new().fg(Color::White)
                    };
                    spans.push(Span::styled(label, style));
                }
                ratatui::widgets::ListItem::new(Line::from(spans))
            })
            .collect();
        (rows, detail.selected / cols)
    };

    app.episode_state.select(Some(selected_row));
    // The selected cell is styled individually above; this List highlight is
    // only used for scroll tracking, so it must not repaint the row.
    let list = List::new(rows);
    f.render_stateful_widget(list, inner, &mut app.episode_state);
}

// ------------------------------------------------------------------- footer

fn render_footer(f: &mut Frame, area: Rect, app: &App) {
    let mut spans = Vec::new();

    if let Some(player) = &app.playing {
        spans.push(Span::styled(
            format!(
                "{} E{} ",
                truncate(&player.context.item.title, 30),
                player.context.episode
            ),
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
        ));
        let bar_width = 14usize;
        let filled = (player.progress() * bar_width as f64).round() as usize;
        spans.push(Span::styled("█".repeat(filled), Style::new().fg(ACCENT)));
        spans.push(Span::styled(
            "░".repeat(bar_width.saturating_sub(filled)),
            Style::new().fg(MUTED),
        ));
        spans.push(Span::styled(
            format!(
                " {}/{}  ",
                format_time(player.position()),
                if player.duration() > 0.0 {
                    format_time(player.duration())
                } else {
                    "--:--".to_string()
                }
            ),
            Style::new().fg(MUTED),
        ));
        if player.paused() {
            spans.push(Span::styled(
                "❚❚ paused  ",
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            ));
        }
        spans.push(Span::styled(
            "space pause · [ ] seek · n/p episode · x stop · q quit",
            Style::new().fg(MUTED),
        ));
    } else {
        let hints = match app.screen {
            Screen::Browse if app.focus == Focus::Search => {
                "type to search · Enter search · Esc back · ? help"
            }
            Screen::Browse => {
                "j/k move · Enter open · / search · d sub/dub · r refresh · ? help · q quit"
            }
            Screen::Detail if app.focus == Focus::Goto => {
                "type an episode number · Enter jump · Esc cancel"
            }
            Screen::Detail => "h/l/j/k select · Enter play · / jump · d sub/dub · q back · ? help",
        };
        spans.push(Span::styled(hints, Style::new().fg(MUTED)));
        if app.loading_play {
            spans.push(Span::styled(
                format!("   {} resolving streams…", spinner(app.frame)),
                Style::new().fg(ACCENT),
            ));
        }
    }

    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ------------------------------------------------------------------ overlays

fn render_overlay(f: &mut Frame, app: &App) {
    let Some(overlay) = &app.overlay else {
        return;
    };
    match overlay {
        Overlay::Help => {
            let rect = centered(f.area(), 64, 18);
            f.render_widget(Clear, rect);
            let block = Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::new().fg(ACCENT))
                .title(Span::styled(" Help ", Style::new().fg(ACCENT)));
            let lines = vec![
                help_line("j / k, ↑ / ↓", "move the selection"),
                help_line("h / l, ← / →", "move between episodes"),
                help_line("Enter", "open an anime / play an episode"),
                help_line("/", "focus the search bar / jump to an episode"),
                help_line("d", "toggle sub / dub"),
                help_line("r", "repeat the last search"),
                help_line("space", "pause or resume playback"),
                help_line("[ / ]", "seek 10 seconds"),
                help_line("n / p", "next / previous episode"),
                help_line("x", "stop playback"),
                help_line("g / G", "jump to the first / last item"),
                help_line("?", "show this help"),
                help_line("q", "back / quit"),
                Line::from(""),
                Line::from(Span::styled(
                    "Press any key to close",
                    Style::new().fg(MUTED),
                )),
            ];
            f.render_widget(
                Paragraph::new(Text::from(lines))
                    .block(block)
                    .wrap(Wrap { trim: false }),
                rect,
            );
        }
        Overlay::PostPlay(post) => {
            let rect = centered(f.area(), 58, 9);
            f.render_widget(Clear, rect);
            let block = Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::new().fg(ACCENT))
                .title(Span::styled(" Finished ", Style::new().fg(ACCENT)));
            let lines = vec![
                Line::from(Span::styled(
                    format!(
                        "{} Episode {}",
                        post.context.item.title, post.context.episode
                    ),
                    Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(vec![
                    Span::styled("n", Style::new().fg(ACCENT)),
                    Span::raw(" next   "),
                    Span::styled("p", Style::new().fg(ACCENT)),
                    Span::raw(" previous   "),
                    Span::styled("r", Style::new().fg(ACCENT)),
                    Span::raw(" replay"),
                ]),
                Line::from(vec![
                    Span::styled("e", Style::new().fg(ACCENT)),
                    Span::raw(" episodes   "),
                    Span::styled("/", Style::new().fg(ACCENT)),
                    Span::raw(" search   "),
                    Span::styled("Esc", Style::new().fg(ACCENT)),
                    Span::raw(" close"),
                ]),
            ];
            f.render_widget(Paragraph::new(Text::from(lines)).block(block), rect);
        }
    }
}

fn render_toast(f: &mut Frame, app: &App) {
    let Some(toast) = &app.toast else {
        return;
    };
    let area = f.area();
    let message = format!(" {} ", truncate(&toast.message, 70));
    let width = (message.chars().count() as u16).min(area.width);
    if width == 0 {
        return;
    }
    let rect = Rect {
        x: area.width.saturating_sub(width),
        y: area.height.saturating_sub(2),
        width,
        height: 1,
    };
    f.render_widget(Clear, rect);
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            message,
            Style::new().fg(Color::Black).bg(Color::Yellow),
        ))),
        rect,
    );
}

// ------------------------------------------------------------------- helpers

fn spinner(frame: u64) -> &'static str {
    SPINNER[(frame as usize / 2) % SPINNER.len()]
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

fn vertical_center(area: Rect) -> Rect {
    Rect {
        x: area.x,
        y: area.y + area.height / 2,
        width: area.width,
        height: 1,
    }
}

fn help_line(key: &str, description: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("  {key:<14}"), Style::new().fg(ACCENT)),
        Span::styled(description.to_string(), Style::new().fg(Color::Gray)),
    ])
}

fn format_time(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    if minutes >= 60 {
        format!("{}:{:02}:{:02}", minutes / 60, minutes % 60, seconds)
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (index, character) in text.chars().enumerate() {
        if index >= max_chars {
            out.push('…');
            break;
        }
        out.push(character);
    }
    out
}
