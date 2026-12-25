# Runecall Steam Plugin

A standalone Runecall reference plugin for browsing and launching your local Steam library. It reads Steam's local VDF/ACF files and uses Runecall's host HTTP/cache RPCs for optional keyless store enrichment, so it needs no direct network, HTTP, Win32, or async runtime dependencies.

## Features

- **Steam Library (`ste`)** view: a 5-column portrait grid of installed games with local cover art, install/update badges, client-side 0 ms search, and filter dropdown:
  - All Games
  - Recently Played (sorted by last played)
  - Largest First (sorted by install size)
  - Tools and Extras (Steamworks Common Redistributables, Proton/Linux runtimes, and soundtracks)
- **Game actions**: Launch Game (`steam://run/<AppID>`), View Details, View in library (`steam://nav/games/details/<AppID>`), View on Steam Store, Copy AppID, Browse Files (opens the local install folder in File Explorer / the system file manager through a percent-encoded `file://` URI), and Uninstall Game with a destructive confirmation dialog. Grid tiles and the detail view expose the same action set.
- **Rich details view**: wide landscape hero banners (`library_hero.jpg`, `header.jpg`, or `library_capsule.jpg`, falling back to the portrait poster), Markdown description and highlights, Installation section, and a metadata panel with developer, release date, user score, genre/category tags, local play time, store link, size, last played date, library folder, and AppID.
- **Keyless Steam Store enrichment**: opening a game detail fetches public data from `store.steampowered.com` (app details and review summary, no API key) through Runecall's host HTTP RPC. Results are cached locally for 7 days under `store:v1:<AppID>`, so repeat opens are instant and offline. On a cache miss the detail view opens immediately with local data and fills in progressively; failures are ignored independently and fall back cleanly to local metadata.
- **Local play time**: reads `userdata/<id>/config/localconfig.vdf` when present, takes the highest `Playtime` value across accounts, and shows it as hours or minutes. Missing or malformed files are skipped.
- **Automatic root-search sync**: opening the Steam Library scans installed games and calls `host.index_replace` with game entries (excluding tools, redistributables, and soundtracks). Opening `ste ` once populates 0 ms root-search quick launch. This call is best-effort and any failure is logged to stderr without failing the grid.
- **Sync Steam Library (`sync-library`)**: explicit index refresh command that rebuilds the root-search entries.
- **Open Steam (`open-steam`)**: brings the Steam client to the front with `steam://open/main` and closes the overlay with a success toast.
- **Local artwork**: resolves cached Steam artwork from `appcache/librarycache/` in direct, hashed, and flat layouts:
  - hashed layout: `librarycache/<AppID>/<hash>/` subdirectories (one level deep) are scanned alongside direct children of `librarycache/<AppID>/`; direct children win when the same filename exists in both places, filenames match case-insensitively, and `library_hero_blur.jpg` is ignored
  - portrait posters: `library_600x900.jpg` > `library_600x900_2x.jpg` > `library_capsule.jpg` > `library_capsule_2x.jpg` > `header.jpg` > `library_header.jpg`
  - wide hero banners: `library_hero.jpg` > `library_hero_2x.jpg` > `header.jpg` > `library_header.jpg` > `library_capsule.jpg` > `library_capsule_2x.jpg`; falls back to the portrait poster when no wide banner exists
  - flat fallbacks: `librarycache/<AppID>_library_600x900.jpg`, `<AppID>_library_capsule.jpg`, `<AppID>_library_hero.jpg`, `<AppID>_header.jpg`
  - falls back to the built-in `game` icon when no artwork is available.
- **Preferences**: `steam_path` directory override used when auto-detection fails.
- **Plugin icon**: `assets/steam.svg` is declared as the manifest icon and appears in Runecall plugin rows, root search, and view headers. Commands inherit it automatically.
- **Multi-drive libraries**: games installed in secondary Steam library folders are discovered automatically. Runecall resolves `$STEAM_LIBRARIES` from `<STEAM_DIR>/steamapps/libraryfolders.vdf`, so paths such as `D:\SteamLibrary` stay readable without widening permissions beyond your Steam folders.

## Project layout

```text
Cargo.toml
plugin.toml          Runecall manifest (protocol = 1)
assets/steam.svg     Monochrome Steam plugin icon (24x24 SVG, rasterized by Runecall)
src/main.rs          Plugin trait implementation, UI builders, end-to-end run_io test
src/steam.rs         Steam discovery, classification, artwork/hero lookup, playtime, formatting
src/store.rs         Keyless Steam Store enrichment parsing, HTML cleanup, and 7-day caching
src/vdf.rs           Pure Rust Valve KeyValues (VDF/ACF) parser
```

## Dependencies

`Cargo.toml` uses the minimal dependency set:

- `runecall-plugin-sdk` (currently a local path dependency for development)
- `serde` and `serde_json`

### Local development dependency

This repository is developed alongside a `rune-command` checkout as a sibling directory:

```toml
[dependencies]
runecall-plugin-sdk = { path = "../rune-command/crates/runecall-plugin-sdk" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
```

Once the SDK is published, a standalone checkout can switch to a git tag or crates.io dependency. Keep `protocol = 1` compatible:

```toml
# Git tag (development / pre-publish)
runecall-plugin-sdk = { git = "https://github.com/runecall/rune-command", tag = "v0.1.0" }

# crates.io (after v1 stabilizes)
runecall-plugin-sdk = "0.1"
```

## Build

```powershell
cargo build --release
```

The manifest expects:

- Windows: `target/release/runecall-steam.exe`
- Linux: `target/release/runecall-steam`

## Testing with Runecall

1. Build the release binary so the path in `plugin.toml` exists:

   ```powershell
   cargo build --release
   ```

2. Add the repository directory to Runecall's `config.toml`:

   ```toml
   plugin_dev_paths = ["C:/bruh/Git/runecall-steam"]
   ```

3. Restart or reload plugins in Runecall, then run the `sync-library` command once from Settings if you want to populate root search immediately. Opening the `Steam Library` (`ste`) view also refreshes the root-search index automatically.

## Commands and permissions

| Command | Mode | Keyword | Purpose |
|---|---|---|---|
| `library` | `view` | `ste` | Browse and launch installed Steam games |
| `sync-library` | `index` | - | Rebuild root-search entries for installed games |
| `open-steam` | `no-view` | - | Bring Steam to the front |

Manifest permissions:

```toml
[permissions]
network = ["store.steampowered.com"]
open_uri = ["steam", "https", "file"]
fs_read = ["$STEAM_DIR", "$STEAM_LIBRARIES"]
registry_read = ["HKCU\\Software\\Valve\\Steam"]
clipboard = true
```

## Filesystem permission scoping and edge cases

Runecall resolves `$STEAM_DIR` for `fs_read` from the `STEAM_DIR` environment variable first, then the Windows registry value `HKCU\Software\Valve\Steam\SteamPath`, then common default Steam install paths. `$STEAM_LIBRARIES` is a multi-root variable: Runecall reads the `path` entries from `<STEAM_DIR>/steamapps/libraryfolders.vdf` (modern object format and legacy numeric entries) and allows those library folders as read-only roots. Only paths under the resolved Steam root or a listed Steam library folder are readable by the plugin.

- **Secondary libraries on other drives**: paths such as `D:\SteamLibrary` are allowed automatically through `$STEAM_LIBRARIES`. If a library listed in `libraryfolders.vdf` still cannot be read (for example it is missing, detached, or the manifest declares only `$STEAM_DIR`), Runecall denies those reads, the plugin logs the denial to stderr, records the library as skipped, and continues loading games from every readable library. It never fails the whole view because one library is unreadable.
- **Custom `steam_path` preference**: if the override points somewhere different from the host's resolved `$STEAM_DIR`, reads for that override are denied. The plugin falls back to registry and default detection. To sideload from a custom Steam folder, set the `STEAM_DIR` environment variable for Runecall to match that folder.
- **Missing or malformed Steam files**: a missing `libraryfolders.vdf` falls back to the main Steam `steamapps` folder; malformed VDF/ACF files are logged to stderr and skipped without crashing.
- **Missing artwork cache**: portraits fall back to the built-in `game` icon; detail views fall back from wide hero banners to the portrait poster and then to no hero image.
- **Browse Files**: derives the folder from `<library_folder>/steamapps/common/<installdir>` (falling back to `steamapps/common` when `installdir` is empty) and opens it as a `file://` URI through Runecall's host `open_uri` handler. Spaces and special characters are percent-encoded, and Windows drive paths, Unix paths, and UNC paths are supported.
- **Store enrichment and offline use**: the plugin only contacts `store.steampowered.com` when opening a detail view without a fresh cache entry. Requests time out after 5 seconds, failures are independent, malformed or partial responses are ignored, and nothing is cached unless useful data was returned. Cached entries live in Runecall's plugin cache for 7 days (`604800` seconds) and can be replaced by a later successful fetch after expiry.
- **Play time lookup**: play time comes from `<STEAM_DIR>/userdata/<id>/config/localconfig.vdf` files capped at 4 MiB. Missing, unreadable, oversized, or malformed account files are skipped, and only installed AppIDs are kept, taking the maximum across accounts.
- **No Steam installation**: the library grid shows an empty state explaining how to configure detection, and `sync-library` replaces the root-search index with zero entries to clear stale results.

## Diagnostics and protocol

- `stdout` carries only newline-delimited JSON-RPC 2.0 messages.
- `stderr` is used for human-readable diagnostics only.
- The crate uses `#![deny(unsafe_code)]` and edition 2024.

## Credits

The Steam logo path in `assets/steam.svg` is adapted from [Simple Icons](https://simpleicons.org/) (CC0 1.0). Steam and the Steam logo are trademarks of Valve Corporation. This project is not affiliated with or endorsed by Valve.

## Verification

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --quiet
cargo build --release
```
