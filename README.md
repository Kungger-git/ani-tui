# ani-tui

A terminal UI for browsing and watching anime. Search with live poster
previews, pick an episode on a grid, and play it in mpv — while the TUI stays
usable in your terminal.

`ani-tui` is a front-end for the scraping core of
[`ani-rs`](../ani-rs), the Rust port of `ani-cli`. Provider access, stream
extraction, history and settings are shared with the CLI instead of being
duplicated.

## Requirements

- Rust (edition 2021)
- [`mpv`](https://mpv.io/) on `PATH` (required for playback)
- `curl` on `PATH`, or a `curl-*` impersonation binary
  (`curl_firefox135`, `curl_chrome136`, `curl_chrome116`, `curl_ff117`) when
  Cloudflare blocks plain curl
- A terminal that supports the Kitty graphics protocol, Sixel or iTerm2
  images for full-quality posters. Anything else falls back to Unicode
  half-blocks, and images can be disabled entirely.

## Build and run

`ani-tui` depends on the sibling `ani-rs` checkout through a path dependency:

```sh
cargo build --release
./target/release/ani-tui "one piece"
```

Run it from this directory:

```sh
cargo run --release -- "frieren"
```

If your `ani-rs` checkout lives somewhere else, adjust the `ani-rs` entry in
`Cargo.toml`.

### Options

```
ani-tui [OPTIONS] [QUERY]...

Arguments:
  [QUERY]...            Initial search query

Options:
      --dub             Start in dub mode
  -q, --quality <QUALITY>   best, worst or a resolution such as 1080
      --no-images       Disable poster images
      --protocol <PROTOCOL>  auto, kitty, sixel, iterm2, halfblocks or none
  -h, --help            Print help
  -V, --version         Print version
```

## Keys

### Browsing results

| Key | Action |
| --- | --- |
| `j` / `k`, `↓` / `↑` | Move the selection |
| `PgDn` / `PgUp` | Move ten results |
| `g` / `G` | First / last result |
| `Enter` | Open the anime and load its episodes |
| `/` or `i` | Focus the search bar |
| `d` | Toggle sub / dub |
| `r` | Repeat the last search |
| `?` | Help |
| `q` | Quit |

### Search bar

Type to edit the query, `Enter` to search, `Esc` to return to the results.

### Episodes

| Key | Action |
| --- | --- |
| `h` / `l`, `←` / `→` | Previous / next episode |
| `j` / `k`, `↓` / `↑` | Next / previous row |
| `PgDn` / `PgUp` | Move five rows |
| `g` / `G` | First / last episode |
| `Enter` | Resolve streams and play |
| `/` | Jump to an episode number |
| `d` | Toggle sub / dub |
| `q` / `Esc` | Back to results |
| `?` | Help |

### While an episode is playing

| Key | Action |
| --- | --- |
| `space` | Pause / resume |
| `[` / `]` | Seek 10 seconds |
| `n` / `p` | Next / previous episode |
| `x` | Stop playback |
| `q` | Quit `ani-tui` (mpv keeps playing in its own window) |

When mpv exits, a small overlay offers the next episode, the previous one, a
replay, the episode list, or a new search.

## Configuration

Provider settings are read through `ani-rs` and are shared with the CLI:

| Variable | Meaning |
| --- | --- |
| `ANI_CLI_MODE` | `sub` (default) or `dub` |
| `ANI_CLI_QUALITY` | `best` (default), `worst` or a resolution |
| `ANI_CLI_PLAYER` | Player command (mpv is required) |
| `ANI_CLI_PLAYER_FLAGS` | Extra mpv arguments, e.g. `--no-border` |
| `ANI_CLI_HIST_DIR` | History directory (default `$XDG_STATE_HOME/ani-cli`) |

TUI-specific settings:

| Variable | Meaning |
| --- | --- |
| `ANI_TUI_PROTOCOL` | `auto`, `kitty`, `sixel`, `iterm2`, `halfblocks`, `none` |
| `ANI_TUI_NO_IMAGES` | `1` disables posters |
| `ANI_TUI_CACHE_DIR` | Override the poster cache directory |

Posters are cached in `$XDG_CACHE_HOME/ani-tui/posters` (or
`~/.cache/ani-tui/posters`) and reused across runs.

Playback history (the last watched episode) is written to the same history file
the CLI uses, so episodes started in the TUI show up in `ani-cli` and vice
versa.

## How it works

- One network worker thread runs search, episode listing and stream
  resolution through `ani_rs::scrape::Scraper`; the UI never blocks on HTTP.
- One poster worker downloads, decodes and encodes posters into terminal
  images, keeping only the visible poster and its neighbours. Stale requests
  are dropped before they start.
- mpv is launched as an external window with an IPC socket. A small observer
  thread subscribes to `time-pos`, `duration` and `pause` and publishes them
  through atomics, so the footer progress bar stays live without blocking key
  handling or drawing.
- The sub/dub track, quality and extra mpv flags mirror `ani-cli`.

## Tests

```sh
cargo test
```

The mpv/IPC integration test is ignored by default because it launches a real
player:

```sh
cargo test -- --ignored
```

## License

GPL-3.0-or-later, matching `ani-rs` and `ani-cli`.
