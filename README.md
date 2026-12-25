# Runecall Steam Plugin

A standalone Runecall reference plugin for browsing and launching your local Steam library. It reads Steam's local VDF/ACF files through the Runecall host RPCs, so it needs no network, HTTP, Win32, or async runtime dependencies.

## Features

- **Steam Library (`ste`)** view: an 8-column portrait grid of installed games with local cover art, install/update badges, client-side 0 ms search, and filter dropdown:
  - All Games
  - Recently Played (sorted by last played)
  - Largest First (sorted by install size)
  - Tools and Extras (Steamworks Common Redistributables, Proton/Linux runtimes, and soundtracks)
- **Game actions**: Launch Game (`steam://run/<AppID>`), View Details, Open Store Page, Copy AppID, and Uninstall Game with a destructive confirmation dialog.
- **Details view**: hero artwork, Markdown summary, AppID, size on disk, last played date, library folder, and store page link.
- **Automatic root-search sync**: opening the Steam Library scans installed games and calls `host.index_replace` with game entries (excluding tools, redistributables, and soundtracks). Opening `ste ` once populates 0 ms root-search quick launch. This call is best-effort and any failure is logged to stderr without failing the grid.
- **Sync Steam Library (`sync-library`)**: explicit index refresh command that rebuilds the root-search entries.
- **Open Steam (`open-steam`)**: brings the Steam client to the front with `steam://open/main` and closes the overlay with a success toast.
- **Local artwork**: resolves cached Steam artwork from `appcache/librarycache/` in both layouts:
  - nested `librarycache/<AppID>/library_600x900.jpg`, `library_capsule.jpg`, `header.jpg`
  - flat `librarycache/<AppID>_library_600x900.jpg`, `librarycache/<AppID>_header.jpg`
  - falls back to the built-in `game` icon when artwork is missing.
- **Preferences**: `steam_path` directory override used when auto-detection fails.
- **Plugin icon**: `assets/steam.svg` is declared as the manifest icon and appears in Runecall plugin rows, root search, and view headers. Commands inherit it automatically.
- **Multi-drive libraries**: games installed in secondary Steam library folders are discovered automatically. Runecall resolves `$STEAM_LIBRARIES` from `<STEAM_DIR>/steamapps/libraryfolders.vdf`, so paths such as `D:\SteamLibrary` stay readable without widening permissions beyond your Steam folders.

## Project layout

```text
Cargo.toml
plugin.toml          Runecall manifest (protocol = 1)
assets/steam.svg     Monochrome Steam plugin icon (24x24 SVG, rasterized by Runecall)
src/main.rs          Plugin trait implementation, UI builders, end-to-end run_io test
src/steam.rs         Steam discovery, classification, artwork lookup, formatting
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
open_uri = ["steam", "https"]
fs_read = ["$STEAM_DIR", "$STEAM_LIBRARIES"]
registry_read = ["HKCU\\Software\\Valve\\Steam"]
clipboard = true
```

## Filesystem permission scoping and edge cases

Runecall resolves `$STEAM_DIR` for `fs_read` from the `STEAM_DIR` environment variable first, then the Windows registry value `HKCU\Software\Valve\Steam\SteamPath`, then common default Steam install paths. `$STEAM_LIBRARIES` is a multi-root variable: Runecall reads the `path` entries from `<STEAM_DIR>/steamapps/libraryfolders.vdf` (modern object format and legacy numeric entries) and allows those library folders as read-only roots. Only paths under the resolved Steam root or a listed Steam library folder are readable by the plugin.

- **Secondary libraries on other drives**: paths such as `D:\SteamLibrary` are allowed automatically through `$STEAM_LIBRARIES`. If a library listed in `libraryfolders.vdf` still cannot be read (for example it is missing, detached, or the manifest declares only `$STEAM_DIR`), Runecall denies those reads, the plugin logs the denial to stderr, records the library as skipped, and continues loading games from every readable library. It never fails the whole view because one library is unreadable.
- **Custom `steam_path` preference**: if the override points somewhere different from the host's resolved `$STEAM_DIR`, reads for that override are denied. The plugin falls back to registry and default detection. To sideload from a custom Steam folder, set the `STEAM_DIR` environment variable for Runecall to match that folder.
- **Missing or malformed Steam files**: a missing `libraryfolders.vdf` falls back to the main Steam `steamapps` folder; malformed VDF/ACF files are logged to stderr and skipped without crashing.
- **Missing artwork cache**: every game simply falls back to the built-in `game` icon.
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
