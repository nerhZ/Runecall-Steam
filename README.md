# Runecall Steam Plugin

A standalone [Runecall](https://github.com/nerhZ/rune-command) plugin for browsing and launching your local Steam library, with a fast 5-column cover grid, a rich game detail view, optional keyless Steam Store enrichment, and automatic root-search indexing.

It talks to Steam's local VDF/ACF files and uses Runecall's host RPCs for filesystem access, store requests, caching, and opening links or folders. The plugin itself needs no direct network, HTTP, Win32, or async runtime dependencies.

## Screenshots

### Steam Library

![Steam Library grid](docs/images/library.png)

A dense cover grid with local Steam artwork, Installed and Update badges, 0 ms client-side search, quick filters (All Games, Recently Played, Largest First, Tools & Extras), and a full action panel on every tile.

### Game Details

![Game detail view](docs/images/detail.png)

Wide landscape hero art, a Markdown description and Highlights list, and a right-hand panel with developer, release date, user score, tags, play time, store link, install size, last played date, library folder, and AppID.

## Features

- **Steam Library (`st`) view**
  - 5-column portrait grid of installed games using local Steam cover art.
  - Filters for All Games, Recent First, Largest First, Tools & Extras (Steamworks Common Redistributables, Proton/Linux runtimes, and soundtracks), and Updates.
  - Client-side filtering for instant search across large libraries.
  - Installed and Update badges derived from Steam's `StateFlags`.
- **Rich game detail view**
  - Wide hero banners (`library_hero.jpg`, `header.jpg`, or `library_capsule.jpg`) with fallback to portrait posters.
  - Markdown body with the game title, short description, bounded About text, genre Highlights, and system requirements when available.
  - Metadata with developer, publisher, release/coming-soon status, review score and count, optional free/price/discount information, feature chips, remaining tags, local status, play time, size, last played date, clickable library/install folders, and AppID.
  - Store, reviews, screenshots, and Steam Community links, plus copy actions for the install path and Store URL.
- **Keyless Steam Store enrichment**
  - Uses public Steam Store endpoints for app details and review summaries. No API keys, accounts, or extra Cargo dependencies.
  - Fetches through Runecall's `host.http_fetch` with a 5-second timeout and a locale-aware 7-day host cache (`store:v3:<language>:<AppID>`).
  - Cache hits open instantly. On a miss, the detail view appears immediately with local data and fills in progressively; the final frame is replaced in place.
  - Only responses where both endpoints succeed are cached for seven days. Partial responses are shown but not cached, so a failed endpoint is retried on the next open.
  - **Refresh Details** invalidates the cached entry and fetches both endpoints again. Failures otherwise fall back cleanly to local metadata with no error banner.
- **Local play time**
  - Reads `userdata/<id>/config/localconfig.vdf`, takes the highest `Playtime` value across accounts, and shows it as hours or minutes when above zero.
- **Complete action set**
  - Launch Game (`steam://run/<AppID>`)
  - Refresh Library (grid) reloads local library data
  - View Details (grid tiles)
  - Refresh Details (detail view)
  - View in library (`steam://nav/games/details/<AppID>`)
  - View in Steam Store (`steam://store/<AppID>`)
  - Copy AppID
  - Copy Install Path and Copy Store URL (detail view)
  - Browse Files (opens the real install folder `<library_folder>/steamapps/common/<installdir>` in File Explorer or the system file manager via a percent-encoded `file://` URI)
  - Uninstall Game (`steam://uninstall/<AppID>`) with a destructive confirmation dialog
  - Back (`Esc`) on the detail view
- **Automatic root-search indexing**
  - Opening the Steam Library scans installed games and calls `host.index_replace` with game-only entries (tools, redistributables, and soundtracks excluded), so `elden ring` or another game title launches directly from root search at 0 ms.
  - Automatic indexing is best-effort in `open_command`: failures are logged to stderr and never block the grid. Incomplete discovery preserves the existing index instead of replacing it with partial results.
  - `sync-library` explicitly rebuilds the index; `open-steam` brings Steam to the front.
- **Multi-drive libraries**
  - Secondary Steam library folders such as `D:\SteamLibrary` work automatically through Runecall's `$STEAM_LIBRARIES` read root, resolved from `<STEAM_DIR>/steamapps/libraryfolders.vdf`.
- **Plugin icon**
  - `assets/steam.svg` is declared as the manifest icon and appears in Runecall plugin rows, root search, and view headers. Commands inherit it automatically.

## Quick Start

### Build

```powershell
cargo build --release
```

The manifest expects:

- Windows: `target/release/runecall-steam.exe`
- Linux: `target/release/runecall-steam`

### Sideload into Runecall

1. Build the release binary so the executable path in `plugin.toml` exists.
2. Add this repository to Runecall's `config.toml`:

   ```toml
   plugin_dev_paths = ["C:/path/to/runecall-steam"]
   ```

3. Restart or reload plugins in Runecall.
4. Open Runecall and either:
   - type `st` and press `Enter` to open the Steam Library grid, or
   - type `st <game>` to jump straight into a filtered library view.
5. Optional: run `sync-library` once from Settings to populate root search immediately. Opening the Steam Library also refreshes the index automatically on each scan.

## Commands

| Command | Mode | Keyword | Purpose |
|---|---|---|---|
| `library` | `view` | `st` | Browse, search, filter, update, and launch installed Steam games |
| `sync-library` | `index` | - | Rebuild root-search entries for installed games |
| `open-steam` | `no-view` | - | Bring the Steam client to the front with `steam://open/main` |

### Preferences

| Key | Kind | Purpose |
|---|---|---|
| `steam_path` | directory | Optional manual Steam installation folder when auto-detection fails |
| `store_language` | text | Steam Store/review language code such as `english`, `french`, or `german`; included in Store URLs and cache keys |

## Permissions

```toml
[permissions]
network = ["store.steampowered.com"]
open_uri = ["steam", "https", "file"]
fs_read = ["$STEAM_DIR", "$STEAM_LIBRARIES"]
registry_read = ["HKCU\\Software\\Valve\\Steam"]
clipboard = true
```

- `network`: only `store.steampowered.com`, used for optional Store detail and review enrichment.
- `open_uri`: Steam client navigation/actions, HTTPS store links, and local `file://` install folders.
- `fs_read`: local Steam files, artwork, and secondary library folders.
- `registry_read`: reads the Windows `SteamPath` value when available.
- `clipboard`: copies AppIDs.

Runecall enforces all of these at the host boundary, so the plugin never performs direct OS or network I/O.

## How It Works

### Library discovery

- Resolves the Steam root from the `steam_path` preference, then Windows registry `HKCU\Software\Valve\Steam\SteamPath`, then common Windows/Linux install locations.
- Reads `steamapps/libraryfolders.vdf` and every `appmanifest_*.acf` across readable libraries.
- Missing, unreadable, or malformed files are logged to stderr and skipped without failing the whole view.
- Apps are classified as games, redistributables, tools (Proton/Linux runtimes), or soundtracks so filters and root-search indexing stay clean.

### Local artwork

Artwork is resolved from `<STEAM_DIR>/appcache/librarycache/` across direct, hashed, and flat layouts:

- **Hashed layout:** scans direct children of `librarycache/<AppID>/` plus one level of `<hash>/` subdirectories. Direct children win when the same filename exists in both places; filenames match case-insensitively; `library_hero_blur.jpg` is ignored.
- **Poster priority:** `library_600x900.jpg` > `library_600x900_2x.jpg` > `library_capsule.jpg` > `library_capsule_2x.jpg` > `header.jpg` > `library_header.jpg`.
- **Hero priority:** `library_hero.jpg` > `library_hero_2x.jpg` > `header.jpg` > `library_header.jpg` > `library_capsule.jpg` > `library_capsule_2x.jpg`, then fallback to the portrait poster.
- **Flat fallbacks:** `<AppID>_library_600x900.jpg`, `<AppID>_library_capsule.jpg`, `<AppID>_library_hero.jpg`, `<AppID>_header.jpg`.
- Missing artwork falls back to the built-in `game` icon (grid) or no hero image (detail view).

### Store enrichment flow

For a detail request:

1. Check `host.cache_get("store:v3:<language>:<AppID>")`. A useful cached payload returns immediately with a `Push` frame and no HTTP requests.
2. On a miss, emit a loading `Push` frame via `ui.render` so the detail view opens immediately with the hero banner and local metadata.
3. Fetch the app-details and review endpoints through `host.http_fetch`, using the configured `store_language` in both URLs.
4. Parse each response independently. Merge useful data for the current frame, but cache the JSON for 7 days (`604800` seconds) only when both endpoints succeed.
5. Return a `Replace` frame with the enriched detail view, or the local-only view when both requests fail or return nothing useful. **Refresh Details** deletes the cache entry and repeats the flow.

Descriptions are cleaned of HTML tags and common entities, then Markdown-escaped before being placed into the detail body. About text and system requirements use block-aware cleanup to preserve paragraphs and are bounded to keep the detail view readable. Inline tags are removed without inserting stray spaces, and plain angle-bracket text is preserved.

### Play time

`userdata/<id>/config/localconfig.vdf` files are read with a 4 MiB cap. Only installed AppIDs are kept and the maximum `Playtime` across accounts wins. Missing, oversized, or malformed account files are skipped. Values render as `45 min`, `42.6 hours`, or are omitted at zero.

## Edge Cases and Troubleshooting

- **Secondary libraries on other drives:** `D:\SteamLibrary` and similar paths are allowed automatically through `$STEAM_LIBRARIES`. If a listed library still cannot be read (missing drive, denied permission, or a host without the variable), the plugin logs it to stderr, records it as skipped, and loads games from every readable library.
- **Custom `steam_path` preference:** the override must resolve inside the host's `STEAM_DIR` root. If it differs, reads are denied and the plugin falls back to registry/default detection. Set the `STEAM_DIR` environment variable for Runecall to match a custom install if needed.
- **Windows and Unix paths:** `Browse Files` percent-encodes spaces, `#`, `%`, and non-ASCII bytes, and handles Windows drive paths, Unix paths, and UNC paths.
- **Store offline or rate-limited:** detail views still open with local metadata and no error banner. Partial responses are shown but not cached; the next open retries the missing endpoint.
- **Play time missing:** older Steam accounts or missing `localconfig.vdf` simply omit the Play Time row.
- **No Steam installation:** the grid shows an empty state explaining how to configure detection. `sync-library` still calls `host.index_replace` with zero entries to clear stale root-search results.

## Development

### Dependencies

`Cargo.toml` uses only:

- `runecall-plugin-sdk`
- `serde` (derive)
- `serde_json`

Zero Win32, HTTP, Tokio, or async crates are used.

The SDK currently comes from the Runecall git tag used by this repository:

```toml
[dependencies]
runecall-plugin-sdk = { git = "https://github.com/nerhZ/Runecall.git", tag = "v0.14.0" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
```

For local framework development, the SDK can instead use a sibling checkout:

```toml
runecall-plugin-sdk = { path = "../rune-command/crates/runecall-plugin-sdk" }
```

Once the SDK is published, standalone checkouts can switch to crates.io:

```toml
runecall-plugin-sdk = "0.1"
```

Keep `protocol = 1` compatible.

### Project Layout

```text
Cargo.toml
plugin.toml          Runecall manifest (protocol = 1)
assets/steam.svg     Monochrome Steam plugin icon (24x24 SVG)
docs/images/         README screenshots
src/main.rs          Plugin trait implementation, UI builders, end-to-end run_io tests
src/steam.rs         Steam discovery, classification, artwork/hero lookup, playtime, formatting
src/store.rs         Keyless Steam Store enrichment parsing, HTML cleanup, and 7-day caching
src/vdf.rs           Pure Rust Valve KeyValues (VDF/ACF) parser
```

### Diagnostics and Protocol

- `stdout` carries only newline-delimited JSON-RPC 2.0 messages.
- `stderr` is used for human-readable diagnostics only.
- The crate uses `#![deny(unsafe_code)]` and edition 2024.

### Verification

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --quiet
cargo build --release
```

## Credits

The Steam logo path in `assets/steam.svg` is adapted from [Simple Icons](https://simpleicons.org/) (CC0 1.0). Steam and the Steam logo are trademarks of Valve Corporation. This project is not affiliated with or endorsed by Valve.
