//! Steam library discovery, tool classification, local artwork lookup, and formatting.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use runecall_plugin_sdk::HostClient;
use runecall_plugin_sdk::proto::rpc::FsDirEntry;

use crate::vdf;

pub const MAX_VDF_BYTES: usize = 1024 * 1024;
pub const MAX_LOCALCONFIG_BYTES: usize = 4 * 1024 * 1024;
pub const STEAM_REGISTRY_KEY: &str = "HKCU\\Software\\Valve\\Steam";
pub const STEAM_REGISTRY_VALUE: &str = "SteamPath";
pub const REDISTRIBUTABLES_APPID: u64 = 228980;

pub const FILTER_ALL: &str = "all";
pub const FILTER_RECENT: &str = "recent";
pub const FILTER_LARGEST: &str = "largest";
pub const FILTER_TOOLS: &str = "tools";
pub const FILTER_UPDATES: &str = "updates";

pub const STATE_UPDATE_REQUIRED: u32 = 0x2;
pub const STATE_UPDATE_QUEUED: u32 = 0x8;
pub const STATE_UPDATE_PAUSED: u32 = 0x200;
pub const STATE_UPDATE_STARTED: u32 = 0x400;

const POSTER_ARTWORK_CANDIDATES: [&str; 6] = [
    "library_600x900.jpg",
    "library_600x900_2x.jpg",
    "library_capsule.jpg",
    "library_capsule_2x.jpg",
    "header.jpg",
    "library_header.jpg",
];
const HERO_ARTWORK_CANDIDATES: [&str; 6] = [
    "library_hero.jpg",
    "library_hero_2x.jpg",
    "header.jpg",
    "library_header.jpg",
    "library_capsule.jpg",
    "library_capsule_2x.jpg",
];
const EXCLUDED_ARTWORK_CANDIDATES: [&str; 1] = ["library_hero_blur.jpg"];

pub trait SteamHost {
    fn read_text(&mut self, path: &str, max_bytes: usize) -> Result<String, String>;
    fn list_dir(&mut self, path: &str) -> Result<Vec<FsDirEntry>, String>;
    fn registry_read(&mut self, key: &str, value_name: &str) -> Result<Option<String>, String>;
}

impl SteamHost for HostClient<'_> {
    fn read_text(&mut self, path: &str, max_bytes: usize) -> Result<String, String> {
        HostClient::fs_read_text(self, path, max_bytes).map_err(|error| error.to_string())
    }

    fn list_dir(&mut self, path: &str) -> Result<Vec<FsDirEntry>, String> {
        HostClient::fs_list_dir(self, path).map_err(|error| error.to_string())
    }

    fn registry_read(&mut self, key: &str, value_name: &str) -> Result<Option<String>, String> {
        HostClient::registry_read(self, key, value_name).map_err(|error| error.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SteamAppKind {
    Game,
    Redistributable,
    Tool,
    Soundtrack,
}

impl SteamAppKind {
    pub fn is_game(self) -> bool {
        matches!(self, Self::Game)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SteamApp {
    pub appid: u64,
    pub name: String,
    pub installdir: String,
    pub size_on_disk: u64,
    pub last_played: u64,
    pub state_flags: u32,
    pub kind: SteamAppKind,
    pub library_folder: String,
}

#[derive(Clone, Debug, Default)]
pub struct LibrarySnapshot {
    pub steam_root: Option<String>,
    pub apps: Vec<SteamApp>,
    pub artwork: HashMap<u64, String>,
    pub hero_artwork: HashMap<u64, String>,
    pub playtime_minutes: HashMap<u64, u64>,
    pub skipped_libraries: Vec<String>,
    pub discovery_complete: bool,
}

pub fn normalize_filter(filter_id: &str) -> &'static str {
    match filter_id {
        FILTER_RECENT => FILTER_RECENT,
        FILTER_LARGEST => FILTER_LARGEST,
        FILTER_TOOLS => FILTER_TOOLS,
        FILTER_UPDATES => FILTER_UPDATES,
        _ => FILTER_ALL,
    }
}

pub fn classify_app(appid: u64, name: &str) -> SteamAppKind {
    let lower = name.trim().to_ascii_lowercase();
    if appid == REDISTRIBUTABLES_APPID || lower == "steamworks common redistributables" {
        return SteamAppKind::Redistributable;
    }
    let is_proton =
        lower == "proton" || lower.starts_with("proton ") || lower.starts_with("proton-");
    let is_runtime = lower.starts_with("steam linux runtime") || lower.starts_with("steam runtime");
    if is_proton || is_runtime {
        return SteamAppKind::Tool;
    }
    if lower.contains("soundtrack") {
        return SteamAppKind::Soundtrack;
    }
    SteamAppKind::Game
}

pub fn is_update_pending(state_flags: u32) -> bool {
    state_flags
        & (STATE_UPDATE_REQUIRED | STATE_UPDATE_QUEUED | STATE_UPDATE_PAUSED | STATE_UPDATE_STARTED)
        != 0
}

pub fn normalize_path(raw: &str) -> String {
    let mut path = raw.trim().trim_matches('"').replace('\\', "/");
    while path.ends_with('/') && path.len() > 1 && !is_drive_root(&path) {
        path.pop();
    }
    path
}

fn is_drive_root(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
}

pub fn join_path(base: &str, child: &str) -> String {
    let separator = if base.contains('\\') && !base.contains('/') {
        '\\'
    } else {
        '/'
    };
    let base = base.trim_end_matches(['/', '\\']);
    let child = child.trim_start_matches(['/', '\\']);
    if base.is_empty() {
        format!("/{child}")
    } else {
        format!("{base}{separator}{child}")
    }
}

pub fn install_folder(app: &SteamApp) -> String {
    let common = join_path(&join_path(&app.library_folder, "steamapps"), "common");
    let raw = app.installdir.trim();
    let normalized = raw.replace('\\', "/");
    let bytes = normalized.as_bytes();
    let has_drive_prefix = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let invalid = raw.is_empty()
        || normalized.contains('/')
        || normalized.contains('\0')
        || has_drive_prefix
        || normalized == "."
        || normalized == "..";
    if invalid {
        common
    } else {
        join_path(&common, &normalized)
    }
}

pub fn file_uri(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut encoded = String::with_capacity(normalized.len() + 8);
    for byte in normalized.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/' | b':') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    if normalized.starts_with("//") {
        format!("file:{encoded}")
    } else if normalized.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

fn push_candidate(candidates: &mut Vec<String>, raw: &str) {
    let normalized = normalize_path(raw);
    if normalized.is_empty() {
        return;
    }
    if candidates
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&normalized))
    {
        return;
    }
    candidates.push(normalized);
}

fn root_candidates(
    host: &mut impl SteamHost,
    steam_path_pref: &str,
    platform: &str,
) -> Vec<String> {
    let mut candidates = Vec::new();
    push_candidate(&mut candidates, steam_path_pref);
    match host.registry_read(STEAM_REGISTRY_KEY, STEAM_REGISTRY_VALUE) {
        Ok(Some(path)) => push_candidate(&mut candidates, &path),
        Ok(None) => {}
        Err(error) => eprintln!("runecall-steam: registry read for SteamPath failed: {error}"),
    }
    if platform.eq_ignore_ascii_case("linux") {
        for fallback in [
            "$HOME/.local/share/Steam",
            "$HOME/.steam/steam",
            "$HOME/.var/app/com.valvesoftware.Steam/.local/share/Steam",
        ] {
            push_candidate(&mut candidates, fallback);
        }
    } else {
        for fallback in [
            "C:/Program Files (x86)/Steam",
            "C:/Program Files/Steam",
            "C:/Steam",
        ] {
            push_candidate(&mut candidates, fallback);
        }
    }
    candidates
}

fn root_is_usable(host: &mut impl SteamHost, root: &str) -> bool {
    let steamapps = join_path(root, "steamapps");
    if host.list_dir(&steamapps).is_ok() {
        return true;
    }
    let library_folders = join_path(&steamapps, "libraryfolders.vdf");
    host.read_text(&library_folders, MAX_VDF_BYTES).is_ok()
}

pub fn load_library(
    host: &mut impl SteamHost,
    steam_path_pref: &str,
    platform: &str,
) -> LibrarySnapshot {
    let candidates = root_candidates(host, steam_path_pref, platform);
    let root = candidates
        .into_iter()
        .find(|candidate| root_is_usable(host, candidate));

    let mut snapshot = LibrarySnapshot::default();
    let Some(root) = root else {
        eprintln!("runecall-steam: no readable Steam installation was found");
        return snapshot;
    };
    snapshot.steam_root = Some(root.clone());
    snapshot.discovery_complete = true;

    let mut libraries = Vec::new();
    push_candidate(&mut libraries, &root);
    let root_steamapps = join_path(&root, "steamapps");
    let library_folders_path = join_path(&root_steamapps, "libraryfolders.vdf");
    let root_steamapps_entries = host.list_dir(&root_steamapps).ok();
    let library_folders_present = root_steamapps_entries.as_ref().is_some_and(|entries| {
        entries
            .iter()
            .any(|entry| !entry.is_dir && entry.name.eq_ignore_ascii_case("libraryfolders.vdf"))
    });
    match host.read_text(&library_folders_path, MAX_VDF_BYTES) {
        Ok(text) => match vdf::parse_library_folders(&text) {
            Ok(paths) => {
                for path in paths {
                    push_candidate(&mut libraries, &path);
                }
            }
            Err(error) => {
                snapshot.discovery_complete = false;
                eprintln!("runecall-steam: could not parse {library_folders_path}: {error}");
            }
        },
        Err(error) => {
            // A missing optional file is normal for a single-library install. If the
            // directory listing also failed, or the file exists but cannot be read,
            // the set of libraries is incomplete.
            if library_folders_present || root_steamapps_entries.is_none() {
                snapshot.discovery_complete = false;
            }
            eprintln!("runecall-steam: could not read {library_folders_path}: {error}");
        }
    }
    let mut apps = Vec::new();
    let mut seen_appids = HashSet::new();
    for library in &libraries {
        let steamapps = join_path(library, "steamapps");
        let entries = match host.list_dir(&steamapps) {
            Ok(entries) => entries,
            Err(error) => {
                snapshot.discovery_complete = false;
                eprintln!("runecall-steam: skipping Steam library {library}: {error}");
                snapshot.skipped_libraries.push(library.clone());
                continue;
            }
        };
        for entry in entries {
            if entry.is_dir {
                continue;
            }
            let lower_name = entry.name.to_ascii_lowercase();
            if !lower_name.starts_with("appmanifest_") || !lower_name.ends_with(".acf") {
                continue;
            }
            let text = match host.read_text(&entry.path, MAX_VDF_BYTES) {
                Ok(text) => text,
                Err(error) => {
                    snapshot.discovery_complete = false;
                    eprintln!("runecall-steam: could not read {}: {error}", entry.path);
                    continue;
                }
            };
            let manifest = match vdf::parse_app_manifest(&text) {
                Ok(manifest) => manifest,
                Err(error) => {
                    snapshot.discovery_complete = false;
                    eprintln!(
                        "runecall-steam: skipping malformed manifest {}: {error}",
                        entry.path
                    );
                    continue;
                }
            };
            if !seen_appids.insert(manifest.appid) {
                continue;
            }
            let kind = classify_app(manifest.appid, &manifest.name);
            apps.push(SteamApp {
                appid: manifest.appid,
                name: manifest.name,
                installdir: manifest.installdir,
                size_on_disk: manifest.size_on_disk,
                last_played: manifest.last_played,
                state_flags: manifest.state_flags,
                kind,
                library_folder: library.clone(),
            });
        }
    }

    apps.sort_by(compare_by_name);
    let (artwork, hero_artwork) = resolve_artwork_maps(host, &root, &apps);
    let installed_appids: HashSet<u64> = apps.iter().map(|app| app.appid).collect();
    let playtime_minutes = load_playtimes(host, &root, &installed_appids);
    snapshot.artwork = artwork;
    snapshot.hero_artwork = hero_artwork;
    snapshot.playtime_minutes = playtime_minutes;
    snapshot.apps = apps;
    snapshot
}

pub fn resolve_artwork_maps(
    host: &mut impl SteamHost,
    root: &str,
    apps: &[SteamApp],
) -> (HashMap<u64, String>, HashMap<u64, String>) {
    let mut artwork = HashMap::new();
    let mut hero_artwork = HashMap::new();
    let cache_dir = join_path(&join_path(root, "appcache"), "librarycache");
    let Ok(top_entries) = host.list_dir(&cache_dir) else {
        return (artwork, hero_artwork);
    };

    for app in apps {
        let appid = app.appid.to_string();
        let app_artwork = top_entries
            .iter()
            .find(|entry| entry.is_dir && entry.name == appid)
            .map(|entry| collect_app_artwork_entries(host, &entry.path))
            .unwrap_or_default();

        let poster = pick_artwork(&app_artwork, &POSTER_ARTWORK_CANDIDATES).or_else(|| {
            pick_flat_artwork(
                &top_entries,
                &[
                    format!("{appid}_library_600x900.jpg"),
                    format!("{appid}_library_capsule.jpg"),
                    format!("{appid}_header.jpg"),
                ],
            )
        });
        let hero = pick_artwork(&app_artwork, &HERO_ARTWORK_CANDIDATES)
            .or_else(|| {
                pick_flat_artwork(
                    &top_entries,
                    &[
                        format!("{appid}_library_hero.jpg"),
                        format!("{appid}_header.jpg"),
                    ],
                )
            })
            .or_else(|| poster.clone());

        if let Some(path) = poster {
            artwork.insert(app.appid, path);
        }
        if let Some(path) = hero {
            hero_artwork.insert(app.appid, path);
        }
    }

    (artwork, hero_artwork)
}

fn collect_app_artwork_entries(host: &mut impl SteamHost, app_dir: &str) -> Vec<FsDirEntry> {
    let Ok(direct_entries) = host.list_dir(app_dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    let mut subdirectories = Vec::new();
    for entry in direct_entries {
        if entry.is_dir {
            subdirectories.push(entry);
        } else if !is_excluded_artwork(&entry.name) {
            files.push(entry);
        }
    }
    for subdirectory in subdirectories {
        let Ok(children) = host.list_dir(&subdirectory.path) else {
            continue;
        };
        for child in children {
            if !child.is_dir && !is_excluded_artwork(&child.name) {
                files.push(child);
            }
        }
    }
    files
}

fn is_excluded_artwork(name: &str) -> bool {
    EXCLUDED_ARTWORK_CANDIDATES
        .iter()
        .any(|excluded| name.eq_ignore_ascii_case(excluded))
}

fn pick_artwork(entries: &[FsDirEntry], candidates: &[&str]) -> Option<String> {
    for candidate in candidates {
        if let Some(entry) = entries
            .iter()
            .find(|entry| !entry.is_dir && entry.name.eq_ignore_ascii_case(candidate))
        {
            return Some(entry.path.clone());
        }
    }
    None
}

fn pick_flat_artwork(entries: &[FsDirEntry], candidates: &[String]) -> Option<String> {
    for candidate in candidates {
        if let Some(entry) = entries
            .iter()
            .find(|entry| !entry.is_dir && entry.name.eq_ignore_ascii_case(candidate.as_str()))
        {
            return Some(entry.path.clone());
        }
    }
    None
}

pub fn load_playtimes(
    host: &mut impl SteamHost,
    root: &str,
    installed_appids: &HashSet<u64>,
) -> HashMap<u64, u64> {
    let mut combined: HashMap<u64, u64> = HashMap::new();
    let userdata_dir = join_path(root, "userdata");
    let Ok(accounts) = host.list_dir(&userdata_dir) else {
        return combined;
    };

    for account in accounts {
        if !account.is_dir {
            continue;
        }
        let localconfig = join_path(&join_path(&account.path, "config"), "localconfig.vdf");
        let text = match host.read_text(&localconfig, MAX_LOCALCONFIG_BYTES) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("runecall-steam: skipping playtime file {localconfig}: {error}");
                continue;
            }
        };
        let playtimes = match vdf::parse_playtime_vdf(&text) {
            Ok(playtimes) => playtimes,
            Err(error) => {
                eprintln!("runecall-steam: skipping malformed {localconfig}: {error}");
                continue;
            }
        };
        for (appid, minutes) in playtimes {
            if !installed_appids.contains(&appid) {
                continue;
            }
            let slot = combined.entry(appid).or_insert(0);
            *slot = (*slot).max(minutes);
        }
    }

    combined
}

pub fn apps_for_filter<'a>(apps: &'a [SteamApp], filter_id: &str) -> Vec<&'a SteamApp> {
    let filter = normalize_filter(filter_id);
    let mut selected: Vec<&SteamApp> = apps
        .iter()
        .filter(|app| {
            if filter == FILTER_TOOLS {
                !app.kind.is_game()
            } else if filter == FILTER_UPDATES {
                app.kind.is_game() && is_update_pending(app.state_flags)
            } else {
                app.kind.is_game()
            }
        })
        .collect();
    match filter {
        FILTER_RECENT => selected.sort_by(|a, b| {
            b.last_played
                .cmp(&a.last_played)
                .then_with(|| compare_by_name(a, b))
        }),
        FILTER_LARGEST => selected.sort_by(|a, b| {
            b.size_on_disk
                .cmp(&a.size_on_disk)
                .then_with(|| compare_by_name(a, b))
        }),
        _ => selected.sort_by(|a, b| compare_by_name(a, b)),
    }
    selected
}

fn compare_by_name(a: &SteamApp, b: &SteamApp) -> Ordering {
    a.name
        .to_ascii_lowercase()
        .cmp(&b.name.to_ascii_lowercase())
        .then_with(|| a.appid.cmp(&b.appid))
}

pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit_index = 0;
    while value >= 1024.0 && unit_index < units.len() - 1 {
        value /= 1024.0;
        unit_index += 1;
    }
    let unit = units[unit_index];
    if value >= 100.0 {
        format!("{value:.0} {unit}")
    } else {
        format!("{value:.1} {unit}")
    }
}

pub fn unix_to_utc_date(seconds: u64) -> String {
    let days = seconds / 86_400;
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year_base = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_base + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn last_played_date(last_played: u64) -> String {
    if last_played == 0 {
        "Never played".to_string()
    } else {
        unix_to_utc_date(last_played)
    }
}

pub fn format_last_played(last_played: u64) -> String {
    if last_played == 0 {
        "Never played".to_string()
    } else {
        format!("Last played {}", unix_to_utc_date(last_played))
    }
}

pub fn format_playtime(minutes: u64) -> Option<String> {
    if minutes == 0 {
        return None;
    }
    if minutes < 60 {
        return Some(format!("{minutes} min"));
    }
    let hours = minutes as f64 / 60.0;
    Some(format!("{hours:.1} hours"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Default)]
    struct FakeHost {
        files: BTreeMap<String, String>,
        registry: Option<String>,
        denied_prefixes: Vec<String>,
    }

    impl FakeHost {
        fn add_file(&mut self, path: &str, content: &str) {
            self.files.insert(path.to_string(), content.to_string());
        }

        fn denied(&self, path: &str) -> bool {
            self.denied_prefixes
                .iter()
                .any(|prefix| path.starts_with(prefix))
        }
    }

    impl SteamHost for FakeHost {
        fn read_text(&mut self, path: &str, _max_bytes: usize) -> Result<String, String> {
            if self.denied(path) {
                return Err(format!("permission denied: {path}"));
            }
            self.files
                .get(path)
                .cloned()
                .ok_or_else(|| format!("file not found: {path}"))
        }

        fn list_dir(&mut self, path: &str) -> Result<Vec<FsDirEntry>, String> {
            if self.denied(path) {
                return Err(format!("permission denied: {path}"));
            }
            let prefix = format!("{}/", path.trim_end_matches('/'));
            let mut seen: BTreeMap<String, bool> = BTreeMap::new();
            for file_path in self.files.keys() {
                let Some(rest) = file_path.strip_prefix(&prefix) else {
                    continue;
                };
                if rest.is_empty() {
                    continue;
                }
                let (name, is_dir) = match rest.split_once('/') {
                    Some((head, _)) => (head, true),
                    None => (rest, false),
                };
                seen.entry(name.to_string()).or_insert(is_dir);
            }
            if seen.is_empty() {
                return Err(format!("directory not found: {path}"));
            }
            Ok(seen
                .into_iter()
                .map(|(name, is_dir)| FsDirEntry {
                    path: format!("{prefix}{name}"),
                    name,
                    is_dir,
                })
                .collect())
        }

        fn registry_read(
            &mut self,
            _key: &str,
            _value_name: &str,
        ) -> Result<Option<String>, String> {
            Ok(self.registry.clone())
        }
    }

    fn test_app(
        appid: u64,
        name: &str,
        kind: SteamAppKind,
        size_gib: u64,
        last_played: u64,
    ) -> SteamApp {
        SteamApp {
            appid,
            name: name.to_string(),
            installdir: name.to_string(),
            size_on_disk: size_gib * 1024_u64.pow(3),
            last_played,
            state_flags: 4,
            kind,
            library_folder: "C:/Steam".to_string(),
        }
    }

    #[test]
    fn resolves_nested_and_flat_librarycache_artwork() {
        let mut host = FakeHost::default();
        host.add_file(
            "C:/Steam/appcache/librarycache/1245620/library_600x900.jpg",
            "nested-cover",
        );
        host.add_file(
            "C:/Steam/appcache/librarycache/1245620/header.jpg",
            "nested-header",
        );
        host.add_file(
            "C:/Steam/appcache/librarycache/440_header.jpg",
            "flat-header",
        );
        host.add_file(
            "C:/Steam/appcache/librarycache/440_library_600x900.jpg",
            "flat-cover",
        );

        let apps = vec![
            test_app(1_245_620, "Elden Ring", SteamAppKind::Game, 70, 0),
            test_app(440, "Team Fortress 2", SteamAppKind::Game, 24, 0),
            test_app(620, "Portal 2", SteamAppKind::Game, 30, 0),
        ];
        let (artwork, hero_artwork) = resolve_artwork_maps(&mut host, "C:/Steam", &apps);

        assert_eq!(
            artwork.get(&1_245_620).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/1245620/library_600x900.jpg")
        );
        assert_eq!(
            artwork.get(&440).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/440_library_600x900.jpg")
        );
        assert!(!artwork.contains_key(&620));
        assert_eq!(
            hero_artwork.get(&1_245_620).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/1245620/header.jpg")
        );
        assert_eq!(
            hero_artwork.get(&440).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/440_header.jpg")
        );
        assert!(!hero_artwork.contains_key(&620));
    }

    #[test]
    fn artwork_uses_secondary_candidates_and_tolerates_missing_cache() {
        let mut host = FakeHost::default();
        host.add_file(
            "C:/Steam/appcache/librarycache/100/library_capsule.jpg",
            "capsule",
        );
        host.add_file(
            "C:/Steam/appcache/librarycache/200_header.jpg",
            "flat-header",
        );
        let apps = vec![
            test_app(100, "Capsule Only", SteamAppKind::Game, 1, 0),
            test_app(200, "Flat Header Only", SteamAppKind::Game, 1, 0),
            test_app(300, "No Art", SteamAppKind::Game, 1, 0),
        ];
        let (artwork, hero_artwork) = resolve_artwork_maps(&mut host, "C:/Steam", &apps);
        assert_eq!(
            artwork.get(&100).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/100/library_capsule.jpg")
        );
        assert_eq!(
            artwork.get(&200).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/200_header.jpg")
        );
        assert!(!artwork.contains_key(&300));
        assert_eq!(
            hero_artwork.get(&100).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/100/library_capsule.jpg")
        );
        assert_eq!(
            hero_artwork.get(&200).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/200_header.jpg")
        );
        assert!(!hero_artwork.contains_key(&300));

        let mut empty_host = FakeHost::default();
        assert_eq!(
            resolve_artwork_maps(&mut empty_host, "C:/Steam", &apps),
            (HashMap::new(), HashMap::new())
        );
    }

    #[test]
    fn resolves_hero_artwork_priority_flat_and_poster_fallback() {
        let mut host = FakeHost::default();
        for file in [
            "100/library_600x900.jpg",
            "100/library_hero.jpg",
            "100/header.jpg",
            "100/library_capsule.jpg",
            "110/library_600x900.jpg",
            "110/header.jpg",
            "110/library_capsule.jpg",
            "120/library_600x900.jpg",
            "120/library_capsule.jpg",
            "130_library_600x900.jpg",
            "130_library_hero.jpg",
            "130_header.jpg",
            "140_header.jpg",
            "150/library_600x900.jpg",
            "160/library_capsule.jpg",
            "160_library_hero.jpg",
        ] {
            host.add_file(&format!("C:/Steam/appcache/librarycache/{file}"), "art");
        }
        let apps = vec![
            test_app(100, "Hero First", SteamAppKind::Game, 1, 0),
            test_app(110, "Header Second", SteamAppKind::Game, 1, 0),
            test_app(120, "Capsule Third", SteamAppKind::Game, 1, 0),
            test_app(130, "Flat Hero", SteamAppKind::Game, 1, 0),
            test_app(140, "Flat Header Only", SteamAppKind::Game, 1, 0),
            test_app(150, "Poster Fallback", SteamAppKind::Game, 1, 0),
            test_app(160, "Nested Capsule Beats Flat", SteamAppKind::Game, 1, 0),
            test_app(170, "No Art", SteamAppKind::Game, 1, 0),
        ];
        let (artwork, hero_artwork) = resolve_artwork_maps(&mut host, "C:/Steam", &apps);

        assert_eq!(
            artwork.get(&100).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/100/library_600x900.jpg")
        );
        assert_eq!(
            hero_artwork.get(&100).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/100/library_hero.jpg")
        );
        assert_eq!(
            hero_artwork.get(&110).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/110/header.jpg")
        );
        assert_eq!(
            hero_artwork.get(&120).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/120/library_capsule.jpg")
        );
        assert_eq!(
            artwork.get(&130).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/130_library_600x900.jpg")
        );
        assert_eq!(
            hero_artwork.get(&130).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/130_library_hero.jpg")
        );
        assert_eq!(
            artwork.get(&140).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/140_header.jpg")
        );
        assert_eq!(
            hero_artwork.get(&140).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/140_header.jpg")
        );
        assert_eq!(
            hero_artwork.get(&150).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/150/library_600x900.jpg")
        );
        assert_eq!(
            hero_artwork.get(&160).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/160/library_capsule.jpg")
        );
        assert!(!artwork.contains_key(&170));
        assert!(!hero_artwork.contains_key(&170));
    }

    #[test]
    fn resolves_hashed_librarycache_artwork_and_ignores_blur() {
        let mut host = FakeHost::default();
        let base = "C:/Steam/appcache/librarycache";
        host.add_file(
            &format!("{base}/3056840/0d4cd1f1afd4e6e99fe65032cac4629204be1c44/library_capsule.jpg"),
            "capsule",
        );
        host.add_file(
            &format!("{base}/3056840/a0eabef08f3856c05d41309b52c279690276f29a/library_hero.jpg"),
            "hero",
        );
        host.add_file(
            &format!(
                "{base}/3056840/a0eabef08f3856c05d41309b52c279690276f29a/library_hero_blur.jpg"
            ),
            "blurred",
        );
        host.add_file(
            &format!("{base}/3056840/d4dca2d43f04cd9c6d576eaf2dceb35ad69eb812/library_header.jpg"),
            "header",
        );
        host.add_file(
            &format!(
                "{base}/3056841/1111111111111111111111111111111111111111/library_600x900_2x.jpg"
            ),
            "poster-2x",
        );
        host.add_file(
            &format!("{base}/3056841/2222222222222222222222222222222222222222/library_hero_2x.jpg"),
            "hero-2x",
        );
        host.add_file(
            &format!(
                "{base}/3056841/2222222222222222222222222222222222222222/library_hero_blur.jpg"
            ),
            "blurred",
        );

        let apps = vec![
            test_app(3_056_840, "Hash Layout", SteamAppKind::Game, 1, 0),
            test_app(3_056_841, "Hash 2x Layout", SteamAppKind::Game, 1, 0),
        ];
        let (artwork, hero_artwork) = resolve_artwork_maps(&mut host, "C:/Steam", &apps);

        assert_eq!(
            artwork.get(&3_056_840).map(String::as_str),
            Some(
                "C:/Steam/appcache/librarycache/3056840/0d4cd1f1afd4e6e99fe65032cac4629204be1c44/library_capsule.jpg"
            )
        );
        assert_eq!(
            hero_artwork.get(&3_056_840).map(String::as_str),
            Some(
                "C:/Steam/appcache/librarycache/3056840/a0eabef08f3856c05d41309b52c279690276f29a/library_hero.jpg"
            )
        );
        assert_eq!(
            artwork.get(&3_056_841).map(String::as_str),
            Some(
                "C:/Steam/appcache/librarycache/3056841/1111111111111111111111111111111111111111/library_600x900_2x.jpg"
            )
        );
        assert_eq!(
            hero_artwork.get(&3_056_841).map(String::as_str),
            Some(
                "C:/Steam/appcache/librarycache/3056841/2222222222222222222222222222222222222222/library_hero_2x.jpg"
            )
        );
        assert!(
            hero_artwork
                .values()
                .all(|path| !path.to_ascii_lowercase().contains("library_hero_blur"))
        );
    }

    #[test]
    fn direct_librarycache_artwork_wins_over_hashed_duplicate() {
        let mut host = FakeHost::default();
        let base = "C:/Steam/appcache/librarycache";
        host.add_file(&format!("{base}/4000/library_600x900.jpg"), "direct-poster");
        host.add_file(
            &format!("{base}/4000/hash123/library_600x900.jpg"),
            "nested-poster",
        );
        host.add_file(&format!("{base}/4000/library_hero.jpg"), "direct-hero");
        host.add_file(
            &format!("{base}/4000/hash123/library_hero.jpg"),
            "nested-hero",
        );
        let apps = vec![test_app(4000, "Direct Wins", SteamAppKind::Game, 1, 0)];
        let (artwork, hero_artwork) = resolve_artwork_maps(&mut host, "C:/Steam", &apps);

        assert_eq!(
            artwork.get(&4000).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/4000/library_600x900.jpg")
        );
        assert_eq!(
            hero_artwork.get(&4000).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/4000/library_hero.jpg")
        );
    }

    #[test]
    fn library_header_is_fallback_and_matching_is_case_insensitive() {
        let mut host = FakeHost::default();
        let base = "C:/Steam/appcache/librarycache";
        host.add_file(
            &format!("{base}/5000/abcdef/LIBRARY_HEADER.JPG"),
            "header-fallback",
        );
        host.add_file(
            &format!("{base}/5000/abcdef/Library_Hero_Blur.JPG"),
            "blurred",
        );
        host.add_file(&format!("{base}/5100_library_capsule.jpg"), "flat-capsule");
        let apps = vec![
            test_app(5000, "Library Header Fallback", SteamAppKind::Game, 1, 0),
            test_app(5100, "Flat Capsule Fallback", SteamAppKind::Game, 1, 0),
        ];
        let (artwork, hero_artwork) = resolve_artwork_maps(&mut host, "C:/Steam", &apps);

        assert_eq!(
            artwork.get(&5000).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/5000/abcdef/LIBRARY_HEADER.JPG")
        );
        assert_eq!(
            hero_artwork.get(&5000).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/5000/abcdef/LIBRARY_HEADER.JPG")
        );
        assert_eq!(
            artwork.get(&5100).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/5100_library_capsule.jpg")
        );
        assert_eq!(
            hero_artwork.get(&5100).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/5100_library_capsule.jpg")
        );
    }

    #[test]
    fn builds_install_folder_paths_and_file_uris() {
        let mut app = test_app(1_245_620, "Elden Ring", SteamAppKind::Game, 70, 0);
        app.library_folder = "D:/SteamLibrary".to_string();
        app.installdir = "Elden Ring".to_string();
        assert_eq!(
            install_folder(&app),
            "D:/SteamLibrary/steamapps/common/Elden Ring"
        );
        assert_eq!(
            file_uri(&install_folder(&app)),
            "file:///D:/SteamLibrary/steamapps/common/Elden%20Ring"
        );

        app.installdir = "   ".to_string();
        assert_eq!(install_folder(&app), "D:/SteamLibrary/steamapps/common");
        assert_eq!(
            file_uri(&install_folder(&app)),
            "file:///D:/SteamLibrary/steamapps/common"
        );

        app.installdir = "Game #1 100%".to_string();
        assert_eq!(
            file_uri(&install_folder(&app)),
            "file:///D:/SteamLibrary/steamapps/common/Game%20%231%20100%25"
        );

        assert_eq!(
            file_uri("/home/user/.local/share/Steam/steamapps/common/Hades"),
            "file:///home/user/.local/share/Steam/steamapps/common/Hades"
        );
        assert_eq!(
            file_uri(r"\\server\share\Steam Library\Game"),
            "file://server/share/Steam%20Library/Game"
        );
        assert_eq!(file_uri("C:/Games/Caf\u{e9}"), "file:///C:/Games/Caf%C3%A9");
    }

    #[test]
    fn formats_sizes_and_dates() {
        let gib = 1024_u64.pow(3);
        let mib = 1024_u64.pow(2);
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(612 * mib), "612 MB");
        assert_eq!(format_size(gib * 482 / 10), "48.2 GB");
        assert_eq!(format_size(70 * gib), "70.0 GB");

        assert_eq!(unix_to_utc_date(0), "1970-01-01");
        assert_eq!(unix_to_utc_date(86_400), "1970-01-02");
        assert_eq!(unix_to_utc_date(951_782_400), "2000-02-29");
        assert_eq!(unix_to_utc_date(1_700_000_000), "2023-11-14");
        assert_eq!(unix_to_utc_date(1_710_000_000), "2024-03-09");
        assert_eq!(last_played_date(0), "Never played");
        assert_eq!(last_played_date(1_700_000_000), "2023-11-14");
        assert_eq!(format_last_played(0), "Never played");
        assert_eq!(format_last_played(1_700_000_000), "Last played 2023-11-14");
        assert_eq!(format_playtime(0), None);
        assert_eq!(format_playtime(45).as_deref(), Some("45 min"));
        assert_eq!(format_playtime(60).as_deref(), Some("1.0 hours"));
        assert_eq!(format_playtime(2_556).as_deref(), Some("42.6 hours"));
    }

    #[test]
    fn classifies_redistributables_runtimes_and_soundtracks() {
        assert_eq!(
            classify_app(REDISTRIBUTABLES_APPID, "Anything"),
            SteamAppKind::Redistributable
        );
        assert_eq!(
            classify_app(1, "Steamworks Common Redistributables"),
            SteamAppKind::Redistributable
        );
        assert_eq!(
            classify_app(2_805_730, "Proton 9.0 (Beta)"),
            SteamAppKind::Tool
        );
        assert_eq!(classify_app(1, "Proton"), SteamAppKind::Tool);
        assert_eq!(
            classify_app(1, "Steam Linux Runtime 3.0 (sniper)"),
            SteamAppKind::Tool
        );
        assert_eq!(classify_app(1, "Steam Runtime"), SteamAppKind::Tool);
        assert_eq!(
            classify_app(1, "Hades Soundtrack"),
            SteamAppKind::Soundtrack
        );
        assert_eq!(classify_app(1, "Hades"), SteamAppKind::Game);

        assert!(!is_update_pending(0));
        assert!(!is_update_pending(4));
        assert!(is_update_pending(6));
        assert!(is_update_pending(12));
    }

    #[test]
    fn filters_and_sorts_games_and_tools() {
        let apps = vec![
            test_app(1, "Alpha", SteamAppKind::Game, 10, 300),
            test_app(2, "Beta", SteamAppKind::Game, 50, 100),
            test_app(3, "Gamma", SteamAppKind::Game, 20, 200),
            test_app(4, "Proton Experimental", SteamAppKind::Tool, 1, 0),
            test_app(5, "Some Soundtrack", SteamAppKind::Soundtrack, 1, 0),
            test_app(6, "Common Redist", SteamAppKind::Redistributable, 1, 0),
        ];

        let names = |filter: &str| -> Vec<u64> {
            apps_for_filter(&apps, filter)
                .into_iter()
                .map(|app| app.appid)
                .collect()
        };
        assert_eq!(names(FILTER_ALL), vec![1, 2, 3]);
        assert_eq!(names(FILTER_RECENT), vec![1, 3, 2]);
        assert_eq!(names(FILTER_LARGEST), vec![2, 3, 1]);
        assert_eq!(names(FILTER_TOOLS), vec![6, 4, 5]);
        assert_eq!(names("unknown"), vec![1, 2, 3]);
    }

    #[test]
    fn updates_filter_only_contains_pending_games() {
        let mut apps = vec![
            test_app(1, "Alpha", SteamAppKind::Game, 1, 0),
            test_app(2, "Beta", SteamAppKind::Game, 1, 0),
            test_app(3, "Proton", SteamAppKind::Tool, 1, 0),
        ];
        apps[0].state_flags = 6;
        apps[2].state_flags = 2;
        let updates = apps_for_filter(&apps, FILTER_UPDATES)
            .into_iter()
            .map(|app| app.appid)
            .collect::<Vec<_>>();
        assert_eq!(updates, vec![1]);
    }

    #[test]
    fn extracts_playtime_from_multiple_accounts_taking_max_and_skipping_bad_files() {
        let mut host = FakeHost::default();
        host.add_file(
            "C:/Steam/userdata/111/config/localconfig.vdf",
            r#"
            "UserLocalConfigStore"
            {
                "Software"
                {
                    "Valve"
                    {
                        "Steam"
                        {
                            "apps"
                            {
                                "1245620" { "Playtime" "2556" "LastPlayed" "1710000000" }
                                "620" { "Playtime" "30" }
                                "999" { "Playtime" "500" }
                            }
                        }
                    }
                }
            }
            "#,
        );
        host.add_file(
            "C:/Steam/userdata/222/config/localconfig.vdf",
            r#"
            "UserLocalConfigStore"
            {
                "Software"
                {
                    "Valve"
                    {
                        "Steam"
                        {
                            "apps"
                            {
                                "1245620" { "Playtime" "2400" }
                                "620" { "Playtime" "45" }
                                "440" { "Playtime" "0" }
                            }
                        }
                    }
                }
            }
            "#,
        );
        host.add_file(
            "C:/Steam/userdata/333/config/localconfig.vdf",
            r#""UserLocalConfigStore" { "Software" { "Valve" "#,
        );
        host.add_file("C:/Steam/userdata/444/notes.txt", "no localconfig here");
        let installed: HashSet<u64> = [1_245_620, 620, 440].into_iter().collect();

        let playtimes = load_playtimes(&mut host, "C:/Steam", &installed);
        assert_eq!(playtimes.get(&1_245_620), Some(&2_556));
        assert_eq!(playtimes.get(&620), Some(&45));
        assert_eq!(playtimes.get(&440), Some(&0));
        assert!(!playtimes.contains_key(&999));

        let mut missing_host = FakeHost::default();
        assert!(load_playtimes(&mut missing_host, "C:/Steam", &installed).is_empty());
    }

    #[test]
    fn load_library_reads_all_accessible_libraries_and_skips_denied_ones() {
        let mut host = FakeHost {
            registry: Some(r"C:\Steam".to_string()),
            ..FakeHost::default()
        };
        host.add_file(
            "C:/Steam/steamapps/libraryfolders.vdf",
            r#"
            "libraryfolders"
            {
                "0" { "path" "C:\\Steam" }
                "1" { "path" "D:\\SteamLibrary" }
                "2" { "path" "E:\\LockedLibrary" }
            }
            "#,
        );
        host.add_file(
            "C:/Steam/steamapps/appmanifest_440.acf",
            r#""AppState" { "appid" "440" "name" "Team Fortress 2" "SizeOnDisk" "25769803776" "LastPlayed" "1700000000" "StateFlags" "4" }"#,
        );
        host.add_file(
            "D:/SteamLibrary/steamapps/appmanifest_1245620.acf",
            r#""AppState" { "appid" "1245620" "name" "ELDEN RING" "SizeOnDisk" "75161927680" "LastPlayed" "1710000000" "StateFlags" "4" }"#,
        );
        host.add_file(
            "E:/LockedLibrary/steamapps/appmanifest_999.acf",
            r#""AppState" { "appid" "999" "name" "Hidden Game" }"#,
        );
        host.denied_prefixes.push("E:/LockedLibrary".to_string());
        host.add_file(
            "C:/Steam/appcache/librarycache/1245620/library_600x900.jpg",
            "cover",
        );
        host.add_file(
            "C:/Steam/appcache/librarycache/1245620/library_hero.jpg",
            "hero",
        );
        host.add_file(
            "C:/Steam/userdata/111/config/localconfig.vdf",
            r#""UserLocalConfigStore" { "Software" { "Valve" { "Steam" { "apps" { "1245620" { "Playtime" "2556" } } } } } }"#,
        );

        let snapshot = load_library(&mut host, "", "windows");
        assert_eq!(snapshot.steam_root.as_deref(), Some("C:/Steam"));
        let names: Vec<&str> = snapshot.apps.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, vec!["ELDEN RING", "Team Fortress 2"]);
        assert_eq!(snapshot.apps[0].library_folder.as_str(), "D:/SteamLibrary");
        assert_eq!(
            snapshot.skipped_libraries,
            vec!["E:/LockedLibrary".to_string()]
        );
        assert!(snapshot.artwork.contains_key(&1_245_620));
        assert_eq!(
            snapshot.hero_artwork.get(&1_245_620).map(String::as_str),
            Some("C:/Steam/appcache/librarycache/1245620/library_hero.jpg")
        );
        assert_eq!(snapshot.playtime_minutes.get(&1_245_620), Some(&2_556));
        assert!(!snapshot.playtime_minutes.contains_key(&440));
    }

    #[test]
    fn steam_path_preference_is_tried_before_registry() {
        let mut host = FakeHost {
            registry: Some("C:/RegistrySteam".to_string()),
            ..FakeHost::default()
        };
        host.add_file(
            "C:/RegistrySteam/steamapps/appmanifest_1.acf",
            r#""AppState" { "appid" "1" "name" "Registry Game" }"#,
        );
        host.add_file(
            "D:/PrefSteam/steamapps/appmanifest_2.acf",
            r#""AppState" { "appid" "2" "name" "Preference Game" }"#,
        );

        let snapshot = load_library(&mut host, r"D:\PrefSteam", "windows");
        assert_eq!(snapshot.steam_root.as_deref(), Some("D:/PrefSteam"));
        assert_eq!(snapshot.apps.len(), 1);
        assert_eq!(snapshot.apps[0].name, "Preference Game");
    }
}
