#![deny(unsafe_code)]

mod steam;
mod store;
mod vdf;

use std::collections::HashSet;

use runecall_plugin_sdk::builders::*;
use runecall_plugin_sdk::proto::PROTOCOL_VERSION;
use runecall_plugin_sdk::proto::capabilities;
use runecall_plugin_sdk::proto::rpc::{
    ActionInvokedParams, CommandIndexSyncParams, CommandNoViewParams, CommandOpenParams,
    CommandOutcome, ERR_INVALID_PARAMS, IndexEntry, IndexSyncResult, InitializeParams,
    InitializeResult, NavPoppedParams, RpcError, SearchChangedParams,
};
use runecall_plugin_sdk::{HostClient, Plugin, SdkError, run_stdio};
use serde_json::json;

use crate::steam::{
    FILTER_ALL, FILTER_LARGEST, FILTER_RECENT, FILTER_TOOLS, LibrarySnapshot, SteamApp,
};
use crate::store::StoreEnrichment;

const PROGRAM_NAME: &str = "runecall-steam";

#[derive(Debug)]
struct SteamPlugin {
    steam_path_pref: String,
    platform: String,
    snapshot: Option<LibrarySnapshot>,
    selected_filter: &'static str,
}

impl Default for SteamPlugin {
    fn default() -> Self {
        Self {
            steam_path_pref: String::new(),
            platform: "windows".to_string(),
            snapshot: None,
            selected_filter: FILTER_ALL,
        }
    }
}

impl SteamPlugin {
    fn build_grid(&self) -> GridView {
        let snapshot = self.snapshot.as_ref();
        let apps = snapshot.map(|value| value.apps.as_slice()).unwrap_or(&[]);
        let filtered = steam::apps_for_filter(apps, self.selected_filter);

        let mut view = GridView::new("library", "Steam Library")
            .placeholder("Search Steam games...")
            .columns(5)
            .aspect(GridAspect::Portrait2x3)
            .fit(ImageFit::Cover)
            .client_filtering(true)
            .filter(FilterDropdown {
                id: "filter".to_string(),
                placeholder: Some("Filter".to_string()),
                value: Some(self.selected_filter.to_string()),
                options: vec![
                    FilterOption {
                        id: FILTER_ALL.to_string(),
                        label: "All Games".to_string(),
                    },
                    FilterOption {
                        id: FILTER_RECENT.to_string(),
                        label: "Recently Played".to_string(),
                    },
                    FilterOption {
                        id: FILTER_LARGEST.to_string(),
                        label: "Largest First".to_string(),
                    },
                    FilterOption {
                        id: FILTER_TOOLS.to_string(),
                        label: "Tools & Extras".to_string(),
                    },
                ],
            });

        if filtered.is_empty() {
            view = view.empty_state(build_empty_state(self.selected_filter, snapshot));
        } else {
            for app in filtered {
                view = view.item(build_grid_item(snapshot, app));
            }
        }
        view
    }

    fn find_app(&self, params: &ActionInvokedParams) -> Option<&SteamApp> {
        let snapshot = self.snapshot.as_ref()?;
        let item_id = params.item_id.trim();
        let payload_appid = params.payload.get("appid").and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse::<u64>().ok()))
        });
        snapshot
            .apps
            .iter()
            .find(|app| app.appid.to_string() == item_id || Some(app.appid) == payload_appid)
    }
}

impl Plugin for SteamPlugin {
    fn initialize(
        &mut self,
        params: InitializeParams,
        _host: &mut HostClient<'_>,
    ) -> Result<InitializeResult, SdkError> {
        if params.protocol_version != PROTOCOL_VERSION {
            return Err(SdkError::ProtocolMismatch {
                expected: PROTOCOL_VERSION,
                got: params.protocol_version,
            });
        }
        self.platform = params.platform;
        self.steam_path_pref = params
            .preferences
            .get("steam_path")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        Ok(InitializeResult {
            protocol_version: PROTOCOL_VERSION,
            capabilities: vec![
                capabilities::GRID.to_string(),
                capabilities::DETAIL.to_string(),
                capabilities::ACTION_PANEL.to_string(),
                capabilities::INDEX_SYNC.to_string(),
                capabilities::OPEN_URI.to_string(),
                capabilities::FS_READ.to_string(),
                capabilities::REGISTRY_READ.to_string(),
                capabilities::CLIENT_FILTERING.to_string(),
                capabilities::CONFIRM_ACTION.to_string(),
                capabilities::CLIPBOARD.to_string(),
                capabilities::HTTP_FETCH.to_string(),
                capabilities::CACHE.to_string(),
            ],
        })
    }

    fn open_command(
        &mut self,
        params: CommandOpenParams,
        host: &mut HostClient<'_>,
    ) -> Result<RenderFrame, SdkError> {
        match params.command_id.as_str() {
            "library" => {
                let snapshot = steam::load_library(host, &self.steam_path_pref, &self.platform);
                populate_index_best_effort(&snapshot, host);
                self.snapshot = Some(snapshot);
                Ok(RenderFrame::replace(self.build_grid()))
            }
            other => Err(SdkError::Rpc(RpcError::new(
                ERR_INVALID_PARAMS,
                format!("unknown command: {other}"),
            ))),
        }
    }

    fn search_changed(
        &mut self,
        params: SearchChangedParams,
        _host: &mut HostClient<'_>,
    ) -> Result<RenderFrame, SdkError> {
        if let Some(filter_id) = params.filter_id.as_deref()
            && !filter_id.is_empty()
        {
            self.selected_filter = steam::normalize_filter(filter_id);
        }
        Ok(RenderFrame::replace(self.build_grid()))
    }

    fn action_invoked(
        &mut self,
        params: ActionInvokedParams,
        host: &mut HostClient<'_>,
    ) -> Result<RenderFrame, SdkError> {
        match params.action_id.as_str() {
            "view-details" | "details" => {
                let Some(app) = self.find_app(&params) else {
                    return Ok(RenderFrame::noop());
                };
                let appid = app.appid;
                if let Some(enrichment) = store::load_cached(host, appid) {
                    return Ok(RenderFrame::push(build_detail_view(
                        self.snapshot.as_ref(),
                        app,
                        Some(&enrichment),
                        false,
                    )));
                }
                let loading_frame =
                    RenderFrame::push(build_detail_view(self.snapshot.as_ref(), app, None, true));
                let loading_pushed = match host.emit_render(&loading_frame) {
                    Ok(()) => true,
                    Err(error) => {
                        eprintln!("{PROGRAM_NAME}: failed to emit loading detail view: {error}");
                        false
                    }
                };
                let enrichment = store::fetch_and_cache(host, appid);
                let enrichment = enrichment.is_useful().then_some(&enrichment);
                Ok(final_detail_frame(
                    loading_pushed,
                    self.snapshot.as_ref(),
                    app,
                    enrichment,
                ))
            }
            "back" => Ok(RenderFrame::pop()),
            _ => Ok(RenderFrame::noop()),
        }
    }

    fn nav_popped(
        &mut self,
        _params: NavPoppedParams,
        _host: &mut HostClient<'_>,
    ) -> Result<Option<RenderFrame>, SdkError> {
        Ok(None)
    }

    fn sync_index(
        &mut self,
        _params: CommandIndexSyncParams,
        host: &mut HostClient<'_>,
    ) -> Result<IndexSyncResult, SdkError> {
        let snapshot = steam::load_library(host, &self.steam_path_pref, &self.platform);
        let entries = build_index_entries(&snapshot);
        let count = host.index_replace(entries)?;
        self.snapshot = Some(snapshot);
        Ok(IndexSyncResult { count })
    }

    fn run_no_view(
        &mut self,
        params: CommandNoViewParams,
        host: &mut HostClient<'_>,
    ) -> Result<CommandOutcome, SdkError> {
        match params.command_id.as_str() {
            "open-steam" => match host.open_uri("steam://open/main") {
                Ok(true) => Ok(CommandOutcome {
                    toast: Some(Toast {
                        title: "Opening Steam".to_string(),
                        message: Some("Bringing Steam to the front".to_string()),
                        style: ToastStyle::Success,
                    }),
                    close_overlay: true,
                }),
                Ok(false) => Ok(CommandOutcome {
                    toast: Some(Toast {
                        title: "Could not open Steam".to_string(),
                        message: Some("Steam could not be launched from Runecall.".to_string()),
                        style: ToastStyle::Error,
                    }),
                    close_overlay: false,
                }),
                Err(error) => {
                    eprintln!("{PROGRAM_NAME}: failed to open Steam: {error}");
                    Ok(CommandOutcome {
                        toast: Some(Toast {
                            title: "Could not open Steam".to_string(),
                            message: Some("Steam could not be launched from Runecall.".to_string()),
                            style: ToastStyle::Error,
                        }),
                        close_overlay: false,
                    })
                }
            },
            other => Err(SdkError::Rpc(RpcError::new(
                ERR_INVALID_PARAMS,
                format!("unknown command: {other}"),
            ))),
        }
    }

    fn shutdown(&mut self, _host: &mut HostClient<'_>) -> Result<(), SdkError> {
        self.snapshot = None;
        Ok(())
    }
}

fn final_detail_frame(
    loading_pushed: bool,
    snapshot: Option<&LibrarySnapshot>,
    app: &SteamApp,
    enrichment: Option<&StoreEnrichment>,
) -> RenderFrame {
    let detail = build_detail_view(snapshot, app, enrichment, false);
    if loading_pushed {
        RenderFrame::replace(detail)
    } else {
        RenderFrame::push(detail)
    }
}

fn populate_index_best_effort(snapshot: &LibrarySnapshot, host: &mut HostClient<'_>) {
    let entries = build_index_entries(snapshot);
    if let Err(error) = host.index_replace(entries) {
        eprintln!("{PROGRAM_NAME}: automatic index sync failed: {error}");
    }
}

fn build_index_entries(snapshot: &LibrarySnapshot) -> Vec<IndexEntry> {
    snapshot
        .apps
        .iter()
        .filter(|app| app.kind.is_game())
        .map(|app| IndexEntry {
            id: format!("steam:{}", app.appid),
            title: app.name.clone(),
            subtitle: Some(if app.size_on_disk > 0 {
                format!("Steam - {}", steam::format_size(app.size_on_disk))
            } else {
                "Steam game".to_string()
            }),
            keywords: vec!["steam".to_string(), "game".to_string()],
            icon: Some(artwork_icon(Some(snapshot), app)),
            action: ActionKind::OpenUri {
                uri: format!("steam://run/{}", app.appid),
            },
        })
        .collect()
}

fn artwork_icon(snapshot: Option<&LibrarySnapshot>, app: &SteamApp) -> IconRef {
    let source = match snapshot.and_then(|value| value.artwork.get(&app.appid)) {
        Some(path) => IconSource::File(path.clone()),
        None => IconSource::Named("game".to_string()),
    };
    IconRef {
        source,
        tint: None,
        rounded: true,
    }
}

fn named_icon(name: &str) -> IconRef {
    IconRef {
        source: IconSource::Named(name.to_string()),
        tint: None,
        rounded: false,
    }
}

fn build_badge(app: &SteamApp) -> Accessory {
    if steam::is_update_pending(app.state_flags) {
        Accessory {
            text: Some("Update".to_string()),
            tag: None,
            icon: None,
            tone: Tone::Warning,
            tooltip: Some("An update is queued or required in Steam".to_string()),
        }
    } else {
        Accessory {
            text: Some("Installed".to_string()),
            tag: None,
            icon: None,
            tone: Tone::Success,
            tooltip: Some(format!("Installed in {}", app.library_folder)),
        }
    }
}

fn uninstall_confirm(app: &SteamApp) -> ConfirmDialog {
    ConfirmDialog {
        title: format!("Uninstall {}?", app.name),
        message: Some("This opens Steam's uninstall flow for this game.".to_string()),
        confirm_label: "Uninstall".to_string(),
        cancel_label: "Cancel".to_string(),
        destructive: true,
    }
}

fn launch_action(app: &SteamApp) -> Action {
    Action::open_uri(
        "launch",
        "Launch Game",
        format!("steam://run/{}", app.appid),
    )
    .icon(named_icon("play"))
    .tone(Tone::Accent)
}

fn view_in_library_action(app: &SteamApp) -> Action {
    Action::open_uri(
        "view-in-library",
        "View in library",
        format!("steam://nav/games/details/{}", app.appid),
    )
    .icon(named_icon("library"))
}

fn store_action(app: &SteamApp) -> Action {
    store_action_with_title(app, "Open Store Page")
}

fn store_action_with_title(app: &SteamApp, title: &str) -> Action {
    Action::open_uri("store", title, format!("steam://store/{}", app.appid))
        .icon(named_icon("external"))
}

fn copy_appid_action(app: &SteamApp) -> Action {
    Action::copy_text("copy-appid", "Copy AppID", app.appid.to_string(), false)
        .icon(named_icon("copy"))
}

fn browse_files_action(app: &SteamApp) -> Action {
    Action::open_uri(
        "browse-files",
        "Browse Files",
        steam::file_uri(&steam::install_folder(app)),
    )
    .icon(named_icon("folder"))
}

fn uninstall_action(app: &SteamApp) -> Action {
    Action::open_uri(
        "uninstall",
        "Uninstall Game",
        format!("steam://uninstall/{}", app.appid),
    )
    .icon(named_icon("warning"))
    .tone(Tone::Danger)
    .confirm(uninstall_confirm(app))
}

fn build_actions(app: &SteamApp) -> ActionPanel {
    ActionPanel::new().section(ActionSection {
        title: Some("Actions".to_string()),
        actions: vec![
            launch_action(app),
            Action::callback(
                "view-details",
                "View Details",
                json!({ "appid": app.appid }),
            )
            .icon(named_icon("book"))
            .shortcut("Ctrl+Enter"),
            view_in_library_action(app),
            store_action(app),
            copy_appid_action(app),
            browse_files_action(app),
            uninstall_action(app),
        ],
    })
}

fn build_detail_actions(app: &SteamApp) -> ActionPanel {
    ActionPanel::new()
        .section(ActionSection {
            title: Some("Actions".to_string()),
            actions: vec![
                launch_action(app),
                view_in_library_action(app),
                store_action_with_title(app, "View on Steam Store"),
                copy_appid_action(app),
                browse_files_action(app),
                uninstall_action(app),
            ],
        })
        .section(ActionSection {
            title: Some("Navigation".to_string()),
            actions: vec![Action::pop("back", "Back").shortcut("Esc")],
        })
}

fn detail_hero_icon(snapshot: Option<&LibrarySnapshot>, app: &SteamApp) -> Option<IconRef> {
    let path = snapshot.and_then(|value| {
        value
            .hero_artwork
            .get(&app.appid)
            .or_else(|| value.artwork.get(&app.appid))
    })?;
    Some(IconRef {
        source: IconSource::File(path.clone()),
        tint: None,
        rounded: true,
    })
}

fn playtime_label(snapshot: Option<&LibrarySnapshot>, app: &SteamApp) -> Option<String> {
    let minutes = snapshot?.playtime_minutes.get(&app.appid).copied()?;
    steam::format_playtime(minutes)
}

fn unique_labels<'a>(values: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut labels = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_ascii_lowercase()) {
            labels.push(trimmed.to_string());
        }
    }
    labels
}

fn detail_highlights(enrichment: Option<&StoreEnrichment>) -> Vec<String> {
    let Some(enrichment) = enrichment else {
        return Vec::new();
    };
    let mut labels = unique_labels(enrichment.categories.iter().chain(enrichment.genres.iter()));
    labels.truncate(5);
    labels
}

fn detail_tag_labels(enrichment: Option<&StoreEnrichment>) -> Vec<String> {
    let Some(enrichment) = enrichment else {
        return Vec::new();
    };
    let mut labels = unique_labels(enrichment.genres.iter().chain(enrichment.categories.iter()));
    labels.truncate(6);
    labels
}

fn review_summary(enrichment: &StoreEnrichment) -> Option<(String, Tone)> {
    let description = enrichment
        .review_desc
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let value = match (enrichment.review_percent, description) {
        (Some(percent), Some(description)) => format!("{percent}% {description}"),
        (Some(percent), None) => format!("{percent}%"),
        (None, Some(description)) => description.to_string(),
        (None, None) => return None,
    };
    let tone = match enrichment.review_percent {
        Some(percent) if percent >= 70 => Tone::Success,
        Some(percent) if percent >= 40 => Tone::Warning,
        Some(_) => Tone::Danger,
        None => Tone::Muted,
    };
    Some((value, tone))
}

fn build_detail_content(
    snapshot: Option<&LibrarySnapshot>,
    app: &SteamApp,
    enrichment: Option<&StoreEnrichment>,
) -> DetailContent {
    let mut markdown = format!("# {}\n\n", app.name);
    let summary = enrichment
        .and_then(|value| value.short_description.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Installed locally in Steam at `{}`.", app.library_folder));
    markdown.push_str(&summary);
    markdown.push_str("\n\n");

    let highlights = detail_highlights(enrichment);
    if !highlights.is_empty() {
        markdown.push_str("## Highlights\n\n");
        for label in &highlights {
            markdown.push_str(&format!("- {label}\n"));
        }
        markdown.push('\n');
    }

    markdown.push_str("## Installation\n\n");
    markdown.push_str(&format!("- Installed in `{}`\n", app.library_folder));
    markdown.push_str(&format!("- AppID `{}`\n", app.appid));
    markdown.push_str(&format!(
        "- Size on disk: {}\n",
        steam::format_size(app.size_on_disk)
    ));

    let mut metadata = Vec::new();
    if let Some(enrichment) = enrichment {
        let developers = enrichment
            .developers
            .iter()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        if !developers.is_empty() {
            metadata.push(MetadataItem::Label {
                title: "Developer".to_string(),
                value: developers,
                tone: Tone::Accent,
            });
        }
        if let Some(release) = enrichment
            .release_date
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            metadata.push(MetadataItem::Label {
                title: "Release".to_string(),
                value: release.to_string(),
                tone: Tone::Neutral,
            });
        }
        if let Some((value, tone)) = review_summary(enrichment) {
            metadata.push(MetadataItem::Label {
                title: "User Score".to_string(),
                value,
                tone,
            });
        }
        let tags = detail_tag_labels(Some(enrichment));
        if !tags.is_empty() {
            let tones = [Tone::Accent, Tone::Success, Tone::Neutral];
            let tags = tags
                .into_iter()
                .enumerate()
                .map(|(index, label)| Accessory {
                    text: None,
                    tag: Some(label),
                    icon: None,
                    tone: tones[index % tones.len()],
                    tooltip: None,
                })
                .collect();
            metadata.push(MetadataItem::TagList {
                title: "Tags".to_string(),
                tags,
            });
        }
    }
    if let Some(playtime) = playtime_label(snapshot, app) {
        metadata.push(MetadataItem::Label {
            title: "Play Time".to_string(),
            value: playtime,
            tone: Tone::Accent,
        });
    }
    metadata.push(MetadataItem::Separator);
    metadata.push(MetadataItem::Link {
        title: "Store Page".to_string(),
        text: "Open Steam store page".to_string(),
        url: format!("https://store.steampowered.com/app/{}", app.appid),
    });
    metadata.push(MetadataItem::Label {
        title: "Size on Disk".to_string(),
        value: steam::format_size(app.size_on_disk),
        tone: Tone::Neutral,
    });
    metadata.push(MetadataItem::Label {
        title: "Last Played".to_string(),
        value: steam::last_played_date(app.last_played),
        tone: Tone::Neutral,
    });
    metadata.push(MetadataItem::Label {
        title: "Library Folder".to_string(),
        value: app.library_folder.clone(),
        tone: Tone::Muted,
    });
    metadata.push(MetadataItem::Label {
        title: "AppID".to_string(),
        value: app.appid.to_string(),
        tone: Tone::Neutral,
    });

    DetailContent {
        markdown: Some(markdown),
        image: detail_hero_icon(snapshot, app),
        metadata,
    }
}

fn build_grid_item(snapshot: Option<&LibrarySnapshot>, app: &SteamApp) -> GridItem {
    let subtitle = format!(
        "{} - {}",
        steam::format_size(app.size_on_disk),
        steam::format_last_played(app.last_played)
    );
    let mut keywords = vec!["steam".to_string()];
    if app.kind.is_game() {
        keywords.push("game".to_string());
    } else {
        keywords.push("tool".to_string());
    }
    keywords.push(app.appid.to_string());

    GridItem::new(
        app.appid.to_string(),
        app.name.clone(),
        artwork_icon(snapshot, app),
    )
    .subtitle(subtitle)
    .badge(build_badge(app))
    .detail(build_detail_content(snapshot, app, None))
    .actions(build_actions(app))
    .keywords(keywords)
}

fn build_detail_view(
    snapshot: Option<&LibrarySnapshot>,
    app: &SteamApp,
    enrichment: Option<&StoreEnrichment>,
    loading: bool,
) -> DetailView {
    DetailView {
        id: format!("detail-{}", app.appid),
        title: app.name.clone(),
        is_loading: loading,
        content: build_detail_content(snapshot, app, enrichment),
        actions: Some(build_detail_actions(app)),
    }
}

fn build_empty_state(filter: &str, snapshot: Option<&LibrarySnapshot>) -> EmptyState {
    let (title, mut description) = if filter == FILTER_TOOLS {
        (
            "No tools or extras found",
            "No Steam redistributables, runtimes, or soundtracks were found.".to_string(),
        )
    } else {
        (
            "No Steam games found",
            "Install games in Steam, then reopen this view.".to_string(),
        )
    };
    if let Some(snapshot) = snapshot {
        if snapshot.steam_root.is_none() {
            description = "No Steam installation was found. Set the Steam Folder Override preference or make sure $STEAM_DIR points to your Steam folder.".to_string();
        } else if !snapshot.skipped_libraries.is_empty() {
            description.push_str(&format!(
                " {} library folder(s) were skipped because they could not be read.",
                snapshot.skipped_libraries.len()
            ));
        }
    }
    EmptyState {
        title: title.to_string(),
        description: Some(description),
        icon: Some(named_icon("game")),
    }
}

fn main() {
    let mut plugin = SteamPlugin::default();
    if let Err(error) = run_stdio(&mut plugin) {
        eprintln!("{PROGRAM_NAME}: fatal error: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, VecDeque};
    use std::io::{self, BufRead, BufReader, Read, Write};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    use runecall_plugin_sdk::proto::PROTOCOL_VERSION;
    use runecall_plugin_sdk::proto::rpc::{
        CacheGetParams, CacheSetParams, CommandOutcome, ERR_HOST_SERVICE, ERR_INVALID_PARAMS,
        ERR_METHOD_NOT_FOUND, FsDirEntry, FsListDirParams, FsReadTextParams, HttpFetchParams,
        IndexEntry, IndexReplaceParams, IndexSyncResult, InitializeResult, OpenUriParams,
        RegistryReadParams, RpcError, RpcId, RpcMessage, RpcRequest, decode_line, encode_line,
        methods,
    };
    use runecall_plugin_sdk::{SdkError, run_io};

    use super::*;

    #[derive(Default)]
    struct ChannelState {
        data: VecDeque<u8>,
        closed: bool,
    }

    struct Channel {
        state: Arc<Mutex<ChannelState>>,
        ready: Arc<Condvar>,
    }

    impl Channel {
        fn new() -> Self {
            Self {
                state: Arc::new(Mutex::new(ChannelState::default())),
                ready: Arc::new(Condvar::new()),
            }
        }

        fn push(&self, bytes: &[u8]) {
            let mut state = self.state.lock().unwrap();
            state.data.extend(bytes);
            self.ready.notify_all();
        }

        fn close(&self) {
            let mut state = self.state.lock().unwrap();
            state.closed = true;
            self.ready.notify_all();
        }

        fn reader(&self) -> ChannelReader {
            ChannelReader {
                channel: self.clone(),
            }
        }

        fn writer(&self) -> ChannelWriter {
            ChannelWriter {
                channel: self.clone(),
            }
        }
    }

    impl Clone for Channel {
        fn clone(&self) -> Self {
            Self {
                state: Arc::clone(&self.state),
                ready: Arc::clone(&self.ready),
            }
        }
    }

    struct ChannelReader {
        channel: Channel,
    }

    impl Read for ChannelReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let mut state = self.channel.state.lock().unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if !state.data.is_empty() {
                    break;
                }
                if state.closed {
                    return Ok(0);
                }
                let now = Instant::now();
                if now >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "channel read timed out",
                    ));
                }
                let (guard, _) = self
                    .channel
                    .ready
                    .wait_timeout(state, deadline - now)
                    .unwrap();
                state = guard;
            }
            let count = state.data.len().min(buf.len());
            for slot in buf.iter_mut().take(count) {
                *slot = state.data.pop_front().expect("queue is non-empty");
            }
            Ok(count)
        }
    }

    struct ChannelWriter {
        channel: Channel,
    }

    impl Write for ChannelWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.channel.push(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct FakeHttpResponse {
        status: u16,
        body: String,
    }

    #[derive(Default)]
    struct FakeHost {
        files: BTreeMap<String, String>,
        registry_steam_path: Option<String>,
        denied_prefixes: Vec<String>,
        index_error: Option<String>,
        index_attempts: usize,
        index_entries: Vec<Vec<IndexEntry>>,
        opened_uris: Vec<String>,
        http_responses: BTreeMap<String, FakeHttpResponse>,
        http_requests: Vec<HttpFetchParams>,
        cache: BTreeMap<String, String>,
        cache_writes: Vec<CacheSetParams>,
    }

    impl FakeHost {
        fn add_file(&mut self, path: &str, content: &str) {
            self.files.insert(path.to_string(), content.to_string());
        }

        fn set_http_response(&mut self, url: &str, status: u16, body: &str) {
            self.http_responses.insert(
                url.to_string(),
                FakeHttpResponse {
                    status,
                    body: body.to_string(),
                },
            );
        }

        fn denied(&self, path: &str) -> bool {
            self.denied_prefixes
                .iter()
                .any(|prefix| path.starts_with(prefix))
        }

        fn read_text(&self, path: &str) -> Result<String, String> {
            if self.denied(path) {
                return Err(format!(
                    "permission denied: path {path} is outside permissions.fs_read roots"
                ));
            }
            self.files
                .get(path)
                .cloned()
                .ok_or_else(|| format!("could not read file: {path}"))
        }

        fn list_dir(&self, path: &str) -> Result<Vec<FsDirEntry>, String> {
            if self.denied(path) {
                return Err(format!(
                    "permission denied: path {path} is outside permissions.fs_read roots"
                ));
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
                return Err(format!("could not read dir: {path}"));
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

        fn serve_request(&mut self, request: &RpcRequest) -> RpcMessage {
            match self.handle_request(request) {
                Ok(result) => RpcMessage::result(request.id.clone(), result),
                Err(error) => RpcMessage::error(request.id.clone(), error),
            }
        }

        fn handle_request(&mut self, request: &RpcRequest) -> Result<Value, RpcError> {
            match request.method.as_str() {
                methods::HOST_FS_READ_TEXT => {
                    let params: FsReadTextParams = parse_host_params(request)?;
                    let content = self
                        .read_text(&params.path)
                        .map_err(|message| RpcError::new(ERR_HOST_SERVICE, message))?;
                    Ok(json!({ "content": content }))
                }
                methods::HOST_FS_LIST_DIR => {
                    let params: FsListDirParams = parse_host_params(request)?;
                    let entries = self
                        .list_dir(&params.path)
                        .map_err(|message| RpcError::new(ERR_HOST_SERVICE, message))?;
                    Ok(json!({ "entries": entries }))
                }
                methods::HOST_REGISTRY_READ => {
                    let params: RegistryReadParams = parse_host_params(request)?;
                    let value = if params.key.eq_ignore_ascii_case(steam::STEAM_REGISTRY_KEY)
                        && params
                            .value_name
                            .eq_ignore_ascii_case(steam::STEAM_REGISTRY_VALUE)
                    {
                        self.registry_steam_path.clone()
                    } else {
                        None
                    };
                    Ok(json!({ "value": value }))
                }
                methods::HOST_INDEX_REPLACE => {
                    let params: IndexReplaceParams = parse_host_params(request)?;
                    self.index_attempts += 1;
                    if let Some(message) = &self.index_error {
                        return Err(RpcError::new(ERR_HOST_SERVICE, message.clone()));
                    }
                    let count = params.entries.len();
                    self.index_entries.push(params.entries);
                    Ok(json!({ "count": count }))
                }
                methods::HOST_OPEN_URI => {
                    let params: OpenUriParams = parse_host_params(request)?;
                    self.opened_uris.push(params.uri);
                    Ok(json!({ "ok": true }))
                }
                methods::HOST_HTTP_FETCH => {
                    let params: HttpFetchParams = parse_host_params(request)?;
                    self.http_requests.push(params.clone());
                    match self.http_responses.get(&params.url) {
                        Some(response) => Ok(json!({
                            "status": response.status,
                            "headers": {},
                            "body": response.body.clone()
                        })),
                        None => Err(RpcError::new(
                            ERR_HOST_SERVICE,
                            format!("offline: {}", params.url),
                        )),
                    }
                }
                methods::HOST_CACHE_GET => {
                    let params: CacheGetParams = parse_host_params(request)?;
                    Ok(json!({ "value": self.cache.get(&params.key).cloned() }))
                }
                methods::HOST_CACHE_SET => {
                    let params: CacheSetParams = parse_host_params(request)?;
                    self.cache.insert(params.key.clone(), params.value.clone());
                    self.cache_writes.push(params);
                    Ok(json!({ "ok": true }))
                }
                other => Err(RpcError::new(
                    ERR_METHOD_NOT_FOUND,
                    format!("unexpected host method in test: {other}"),
                )),
            }
        }
    }

    fn parse_host_params<T: DeserializeOwned>(request: &RpcRequest) -> Result<T, RpcError> {
        serde_json::from_value(request.params.clone()).map_err(|error| {
            RpcError::new(ERR_INVALID_PARAMS, format!("bad test host params: {error}"))
        })
    }

    type PluginThread = JoinHandle<(SteamPlugin, Result<(), SdkError>)>;

    struct Harness {
        host_writer: ChannelWriter,
        plugin_reader: BufReader<ChannelReader>,
        to_plugin: Channel,
        fake: FakeHost,
        next_id: i64,
        handle: PluginThread,
        notifications: Vec<(String, Value)>,
        events: Vec<String>,
    }

    impl Harness {
        fn spawn(fake: FakeHost) -> Self {
            let to_plugin = Channel::new();
            let from_plugin = Channel::new();
            let plugin_reader = BufReader::new(to_plugin.reader());
            let plugin_writer = from_plugin.writer();
            let host_writer = to_plugin.writer();
            let handle = thread::spawn(move || {
                let mut plugin = SteamPlugin::default();
                let result = run_io(&mut plugin, plugin_reader, plugin_writer);
                (plugin, result)
            });
            Self {
                host_writer,
                plugin_reader: BufReader::new(from_plugin.reader()),
                to_plugin,
                fake,
                next_id: 0,
                handle,
                notifications: Vec::new(),
                events: Vec::new(),
            }
        }

        fn write_message(&mut self, message: &RpcMessage) {
            let line = encode_line(message).expect("encode test message");
            self.host_writer
                .write_all(line.as_bytes())
                .expect("write test message");
            self.host_writer.flush().expect("flush test message");
        }

        fn read_message(&mut self) -> RpcMessage {
            let mut line = String::new();
            let count = self
                .plugin_reader
                .read_line(&mut line)
                .expect("read plugin line");
            assert!(count > 0, "unexpected EOF from plugin");
            decode_line(&line).expect("decode plugin line")
        }

        fn call(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
            self.next_id += 1;
            let id = self.next_id;
            self.write_message(&RpcMessage::request(id, method, params));
            loop {
                match self.read_message() {
                    RpcMessage::Response(response) if response.id == RpcId::Int(id) => {
                        if let Some(error) = response.error {
                            return Err(error);
                        }
                        return Ok(response.result.unwrap_or(Value::Null));
                    }
                    RpcMessage::Response(response) => {
                        panic!("unexpected response id {}", response.id);
                    }
                    RpcMessage::Request(request) => {
                        self.events.push(format!("request:{}", request.method));
                        let reply = self.fake.serve_request(&request);
                        self.write_message(&reply);
                    }
                    RpcMessage::Notification(notification) => {
                        self.events
                            .push(format!("notification:{}", notification.method));
                        self.notifications
                            .push((notification.method, notification.params));
                    }
                }
            }
        }

        fn call_ok(&mut self, method: &str, params: Value) -> Value {
            self.call(method, params)
                .unwrap_or_else(|error| panic!("{method} failed: {error}"))
        }

        fn initialize(&mut self) -> InitializeResult {
            let value = self.call_ok(
                methods::INITIALIZE,
                json!({
                    "protocol_version": PROTOCOL_VERSION,
                    "host_version": "0.12.0",
                    "platform": "windows",
                    "capabilities": ["grid", "detail", "action_panel", "index_sync", "open_uri", "fs_read", "registry_read", "client_filtering", "confirm_action", "clipboard", "http_fetch", "cache"],
                    "preferences": { "steam_path": "" },
                    "plugin_dir": "C:/dev/runecall-steam",
                    "cache_dir": "C:/cache/steam"
                }),
            );
            serde_json::from_value(value).expect("initialize result")
        }

        fn finish(self) -> (SteamPlugin, Result<(), SdkError>, FakeHost) {
            let Harness {
                to_plugin,
                fake,
                handle,
                ..
            } = self;
            to_plugin.close();
            let (plugin, result) = handle.join().expect("plugin thread panicked");
            (plugin, result, fake)
        }
    }

    fn app_manifest(
        appid: &str,
        name: &str,
        size_on_disk: &str,
        last_played: &str,
        state_flags: &str,
    ) -> String {
        format!(
            r#""AppState" {{ "appid" "{appid}" "name" "{name}" "installdir" "{name}" "SizeOnDisk" "{size_on_disk}" "LastPlayed" "{last_played}" "StateFlags" "{state_flags}" }}"#
        )
    }

    fn sample_fake_host() -> FakeHost {
        let gib = 1024_u64.pow(3);
        let mib = 1024_u64.pow(2);
        let mut host = FakeHost {
            registry_steam_path: Some("C:/Steam".to_string()),
            ..FakeHost::default()
        };
        host.add_file(
            "C:/Steam/steamapps/libraryfolders.vdf",
            r#"
            "libraryfolders"
            {
                "0"
                {
                    "path" "C:\\Steam"
                    "apps" { "440" "1" "620" "1" "228980" "1" }
                }
                "1"
                {
                    "path" "D:\\SteamLibrary"
                }
                "2"
                {
                    "path" "E:\\LockedLibrary"
                }
            }
            "#,
        );
        host.add_file(
            "C:/Steam/steamapps/appmanifest_440.acf",
            &app_manifest(
                "440",
                "Team Fortress 2",
                &(24 * gib).to_string(),
                "1700000000",
                "4",
            ),
        );
        host.add_file(
            "C:/Steam/steamapps/appmanifest_620.acf",
            &app_manifest("620", "Portal 2", &(30 * gib).to_string(), "946684800", "6"),
        );
        host.add_file(
            "C:/Steam/steamapps/appmanifest_228980.acf",
            &app_manifest(
                "228980",
                "Steamworks Common Redistributables",
                &(500 * mib).to_string(),
                "0",
                "4",
            ),
        );
        host.add_file(
            "C:/Steam/steamapps/appmanifest_2805730.acf",
            &app_manifest(
                "2805730",
                "Proton 9.0 (Beta)",
                &(400 * mib).to_string(),
                "0",
                "4",
            ),
        );
        host.add_file(
            "C:/Steam/steamapps/appmanifest_555.acf",
            &app_manifest(
                "555",
                "Hades Soundtrack",
                &(200 * mib).to_string(),
                "0",
                "4",
            ),
        );
        host.add_file(
            "D:/SteamLibrary/steamapps/appmanifest_1245620.acf",
            &app_manifest(
                "1245620",
                "Elden Ring",
                &(70 * gib).to_string(),
                "1710000000",
                "4",
            ),
        );
        host.add_file(
            "E:/LockedLibrary/steamapps/appmanifest_999.acf",
            &app_manifest("999", "Hidden Game", "1024", "0", "4"),
        );
        host.denied_prefixes.push("E:/LockedLibrary".to_string());
        host.add_file(
            "C:/Steam/appcache/librarycache/1245620/library_hero.jpg",
            "nested-hero",
        );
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
        host.add_file(
            "C:/Steam/userdata/111/config/localconfig.vdf",
            r#""UserLocalConfigStore" { "Software" { "Valve" { "Steam" { "apps" { "1245620" { "Playtime" "2556" } "620" { "Playtime" "30" } } } } } }"#,
        );
        host.add_file(
            "C:/Steam/userdata/222/config/localconfig.vdf",
            r#""UserLocalConfigStore" { "Software" { "Valve" { "Steam" { "apps" { "1245620" { "Playtime" "2400" } "620" { "Playtime" "45" } } } } } }"#,
        );
        host
    }

    const APP_DETAILS_BODY: &str = r#"
    {
        "1245620": {
            "success": true,
            "data": {
                "short_description": "<strong>Rise, Tarnished</strong> &amp; become Elden Lord.",
                "developers": ["FromSoftware Inc."],
                "publishers": ["FromSoftware Inc.", "Bandai Namco Entertainment"],
                "release_date": { "coming_soon": false, "date": "25 Feb, 2022" },
                "genres": [
                    { "id": "1", "description": "Action" },
                    { "id": "3", "description": "RPG" }
                ],
                "categories": [
                    { "id": "2", "description": "Single-player" },
                    { "id": "22", "description": "Steam Achievements" },
                    { "id": "28", "description": "Full controller support" },
                    { "id": "23", "description": "Steam Cloud" }
                ]
            }
        }
    }
    "#;

    const APP_REVIEWS_BODY: &str = r#"
    {
        "success": 1,
        "query_summary": {
            "review_score_desc": "Very Positive",
            "total_positive": 920,
            "total_reviews": 1000
        }
    }
    "#;

    fn sample_enrichment() -> StoreEnrichment {
        StoreEnrichment {
            short_description: Some("Rise, Tarnished & become Elden Lord.".to_string()),
            developers: vec!["FromSoftware Inc.".to_string()],
            publishers: vec![
                "FromSoftware Inc.".to_string(),
                "Bandai Namco Entertainment".to_string(),
            ],
            release_date: Some("25 Feb, 2022".to_string()),
            genres: vec!["Action".to_string(), "RPG".to_string()],
            categories: vec![
                "Single-player".to_string(),
                "Steam Achievements".to_string(),
                "Full controller support".to_string(),
                "Steam Cloud".to_string(),
            ],
            review_percent: Some(92),
            review_desc: Some("Very Positive".to_string()),
        }
    }

    fn metadata_label<'a>(metadata: &'a [MetadataItem], title: &str) -> Option<(&'a str, Tone)> {
        metadata.iter().find_map(|item| match item {
            MetadataItem::Label {
                title: item_title,
                value,
                tone,
            } if item_title == title => Some((value.as_str(), *tone)),
            _ => None,
        })
    }

    fn metadata_link<'a>(metadata: &'a [MetadataItem], title: &str) -> Option<(&'a str, &'a str)> {
        metadata.iter().find_map(|item| match item {
            MetadataItem::Link {
                title: item_title,
                text,
                url,
            } if item_title == title => Some((text.as_str(), url.as_str())),
            _ => None,
        })
    }

    fn metadata_tags<'a>(metadata: &'a [MetadataItem], title: &str) -> Option<&'a [Accessory]> {
        metadata.iter().find_map(|item| match item {
            MetadataItem::TagList {
                title: item_title,
                tags,
            } if item_title == title => Some(tags.as_slice()),
            _ => None,
        })
    }

    fn action_ids(panel: &ActionPanel) -> Vec<&str> {
        panel
            .sections
            .iter()
            .flat_map(|section| section.actions.iter())
            .map(|action| action.id.as_str())
            .collect()
    }

    fn expect_grid(frame: RenderFrame) -> GridView {
        assert_eq!(frame.nav, NavDirective::Replace);
        match frame.view.expect("frame should contain a view") {
            View::Grid(grid) => grid,
            other => panic!("expected grid view, got {other:?}"),
        }
    }

    fn open_library(harness: &mut Harness) -> GridView {
        let frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::COMMAND_OPEN,
            json!({ "command_id": "library", "query": "", "arguments": null }),
        ))
        .expect("library frame");
        expect_grid(frame)
    }

    fn item_titles(grid: &GridView) -> Vec<&str> {
        grid.sections
            .iter()
            .flat_map(|section| section.items.iter())
            .map(|item| item.title.as_str())
            .collect()
    }

    fn assert_game_index_entries(entries: &[IndexEntry]) {
        let expected = [
            (
                "steam:1245620",
                "Elden Ring",
                "Steam - 70.0 GB",
                "steam://run/1245620",
                Some("C:/Steam/appcache/librarycache/1245620/library_600x900.jpg"),
            ),
            (
                "steam:620",
                "Portal 2",
                "Steam - 30.0 GB",
                "steam://run/620",
                None,
            ),
            (
                "steam:440",
                "Team Fortress 2",
                "Steam - 24.0 GB",
                "steam://run/440",
                Some("C:/Steam/appcache/librarycache/440_library_600x900.jpg"),
            ),
        ];
        assert_eq!(entries.len(), expected.len());
        for (entry, (id, title, subtitle, uri, icon_path)) in entries.iter().zip(expected) {
            assert_eq!(entry.id, id);
            assert_eq!(entry.title, title);
            assert_eq!(entry.subtitle.as_deref(), Some(subtitle));
            assert_eq!(
                entry.action,
                ActionKind::OpenUri {
                    uri: uri.to_string()
                }
            );
            assert_eq!(
                entry.keywords,
                vec!["steam".to_string(), "game".to_string()]
            );
            let icon = entry.icon.as_ref().expect("index entry icon");
            match icon_path {
                Some(path) => assert_eq!(icon.source, IconSource::File(path.to_string())),
                None => assert_eq!(icon.source, IconSource::Named("game".to_string())),
            }
        }
    }

    #[test]
    fn end_to_end_library_sync_and_open_steam_flow() {
        let mut harness = Harness::spawn(sample_fake_host());
        let initialize = harness.initialize();
        assert_eq!(initialize.protocol_version, PROTOCOL_VERSION);
        assert!(
            initialize
                .capabilities
                .iter()
                .any(|capability| capability == "grid")
        );

        let library_frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::COMMAND_OPEN,
            json!({ "command_id": "library", "query": "", "arguments": null }),
        ))
        .expect("library frame");
        assert_eq!(harness.fake.index_attempts, 1);
        assert_eq!(harness.fake.index_entries.len(), 1);
        assert_game_index_entries(&harness.fake.index_entries[0]);

        let grid = expect_grid(library_frame);
        assert_eq!(grid.id, "library");
        assert_eq!(grid.title, "Steam Library");
        assert_eq!(grid.columns, 5);
        assert_eq!(grid.aspect, GridAspect::Portrait2x3);
        assert_eq!(grid.fit, ImageFit::Cover);
        assert!(grid.client_filtering);
        assert_eq!(
            grid.search_placeholder.as_deref(),
            Some("Search Steam games...")
        );
        let filter = grid.filter_dropdown.as_ref().expect("filter dropdown");
        assert_eq!(filter.value.as_deref(), Some("all"));
        assert_eq!(
            filter
                .options
                .iter()
                .map(|option| option.id.as_str())
                .collect::<Vec<_>>(),
            vec!["all", "recent", "largest", "tools"]
        );
        assert_eq!(
            item_titles(&grid),
            vec!["Elden Ring", "Portal 2", "Team Fortress 2"]
        );

        let items = &grid.sections[0].items;
        let elden = &items[0];
        assert_eq!(elden.id, "1245620");
        assert_eq!(
            elden.subtitle.as_deref(),
            Some("70.0 GB - Last played 2024-03-09")
        );
        assert_eq!(
            elden.image.source,
            IconSource::File(
                "C:/Steam/appcache/librarycache/1245620/library_600x900.jpg".to_string()
            )
        );
        assert_eq!(
            elden.badge.as_ref().and_then(|badge| badge.text.as_deref()),
            Some("Installed")
        );
        assert!(elden.detail.is_some());

        let portal = &items[1];
        assert_eq!(portal.id, "620");
        assert_eq!(
            portal.subtitle.as_deref(),
            Some("30.0 GB - Last played 2000-01-01")
        );
        assert_eq!(portal.image.source, IconSource::Named("game".to_string()));
        assert_eq!(
            portal
                .badge
                .as_ref()
                .and_then(|badge| badge.text.as_deref()),
            Some("Update")
        );

        let team_fortress = &items[2];
        assert_eq!(team_fortress.id, "440");
        assert_eq!(
            team_fortress.subtitle.as_deref(),
            Some("24.0 GB - Last played 2023-11-14")
        );
        assert_eq!(
            team_fortress.image.source,
            IconSource::File("C:/Steam/appcache/librarycache/440_library_600x900.jpg".to_string())
        );
        let actions = &team_fortress
            .actions
            .as_ref()
            .expect("grid item actions")
            .sections[0]
            .actions;
        assert_eq!(
            actions
                .iter()
                .map(|action| action.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "launch",
                "view-details",
                "view-in-library",
                "store",
                "copy-appid",
                "browse-files",
                "uninstall"
            ]
        );
        assert_eq!(
            actions[0].kind,
            ActionKind::OpenUri {
                uri: "steam://run/440".to_string()
            }
        );
        assert!(matches!(
            &actions[1].kind,
            ActionKind::Callback { payload } if payload["appid"].as_u64() == Some(440)
        ));
        assert_eq!(actions[2].id, "view-in-library");
        assert_eq!(actions[2].title, "View in library");
        assert_eq!(
            actions[2].kind,
            ActionKind::OpenUri {
                uri: "steam://nav/games/details/440".to_string()
            }
        );
        assert_eq!(
            actions[3].kind,
            ActionKind::OpenUri {
                uri: "steam://store/440".to_string()
            }
        );
        assert_eq!(
            actions[4].kind,
            ActionKind::CopyText {
                text: "440".to_string(),
                conceal: false
            }
        );
        assert_eq!(actions[5].id, "browse-files");
        assert_eq!(actions[5].title, "Browse Files");
        assert_eq!(
            actions[5].kind,
            ActionKind::OpenUri {
                uri: "file:///C:/Steam/steamapps/common/Team%20Fortress%202".to_string()
            }
        );
        assert_eq!(
            actions[6].kind,
            ActionKind::OpenUri {
                uri: "steam://uninstall/440".to_string()
            }
        );
        assert_eq!(actions[6].tone, Tone::Danger);
        let confirm = actions[6].confirm.as_ref().expect("uninstall confirm");
        assert!(confirm.destructive);
        assert_eq!(confirm.confirm_label, "Uninstall");
        assert!(confirm.title.contains("Team Fortress 2"));

        let recent_frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::EVENT_SEARCH_CHANGED,
            json!({
                "command_id": "library",
                "view_id": "library",
                "query": "",
                "filter_id": "recent"
            }),
        ))
        .expect("recent frame");
        let recent = expect_grid(recent_frame);
        assert_eq!(
            recent
                .filter_dropdown
                .as_ref()
                .and_then(|filter| filter.value.as_deref()),
            Some("recent")
        );
        assert_eq!(
            item_titles(&recent),
            vec!["Elden Ring", "Team Fortress 2", "Portal 2"]
        );

        let largest_frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::EVENT_SEARCH_CHANGED,
            json!({
                "command_id": "library",
                "view_id": "library",
                "query": "",
                "filter_id": "largest"
            }),
        ))
        .expect("largest frame");
        let largest = expect_grid(largest_frame);
        assert_eq!(
            item_titles(&largest),
            vec!["Elden Ring", "Portal 2", "Team Fortress 2"]
        );

        let tools_frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::EVENT_SEARCH_CHANGED,
            json!({
                "command_id": "library",
                "view_id": "library",
                "query": "",
                "filter_id": "tools"
            }),
        ))
        .expect("tools frame");
        let tools = expect_grid(tools_frame);
        assert_eq!(
            tools
                .filter_dropdown
                .as_ref()
                .and_then(|filter| filter.value.as_deref()),
            Some("tools")
        );
        assert_eq!(
            item_titles(&tools),
            vec![
                "Hades Soundtrack",
                "Proton 9.0 (Beta)",
                "Steamworks Common Redistributables"
            ]
        );

        let cached_enrichment = sample_enrichment();
        harness.fake.cache.insert(
            store::cache_key(1_245_620),
            serde_json::to_string(&cached_enrichment).expect("serialize cached enrichment"),
        );
        let detail_frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::EVENT_ACTION_INVOKED,
            json!({
                "command_id": "library",
                "view_id": "library",
                "item_id": "1245620",
                "action_id": "view-details",
                "payload": { "appid": 1245620 }
            }),
        ))
        .expect("detail frame");
        assert_eq!(detail_frame.nav, NavDirective::Push);
        assert!(harness.notifications.is_empty());
        assert!(harness.fake.http_requests.is_empty());
        let View::Detail(detail) = detail_frame.view.expect("detail view") else {
            panic!("expected detail view");
        };
        assert_eq!(detail.id, "detail-1245620");
        assert_eq!(detail.title, "Elden Ring");
        assert!(!detail.is_loading);
        assert_eq!(
            detail
                .content
                .image
                .as_ref()
                .expect("detail hero image")
                .source,
            IconSource::File("C:/Steam/appcache/librarycache/1245620/library_hero.jpg".to_string())
        );
        let markdown = detail.content.markdown.as_deref().expect("detail markdown");
        assert!(markdown.starts_with("# Elden Ring\n\n"));
        assert!(markdown.contains("Rise, Tarnished & become Elden Lord."));
        assert!(markdown.contains("## Highlights"));
        assert!(markdown.contains("- Single-player"));
        assert!(markdown.contains("- Steam Cloud"));
        assert!(markdown.contains("## Installation"));
        assert!(markdown.contains("- Installed in `D:/SteamLibrary`"));
        assert!(markdown.contains("- AppID `1245620`"));
        assert!(markdown.contains("- Size on disk: 70.0 GB"));
        let metadata = &detail.content.metadata;
        assert_eq!(
            metadata_label(metadata, "Developer"),
            Some(("FromSoftware Inc.", Tone::Accent))
        );
        assert_eq!(
            metadata_label(metadata, "Release"),
            Some(("25 Feb, 2022", Tone::Neutral))
        );
        assert_eq!(
            metadata_label(metadata, "User Score"),
            Some(("92% Very Positive", Tone::Success))
        );
        assert!(
            metadata
                .iter()
                .any(|item| matches!(item, MetadataItem::Separator))
        );
        assert_eq!(
            metadata_link(metadata, "Store Page"),
            Some((
                "Open Steam store page",
                "https://store.steampowered.com/app/1245620"
            ))
        );
        assert_eq!(
            metadata_label(metadata, "Size on Disk"),
            Some(("70.0 GB", Tone::Neutral))
        );
        assert_eq!(
            metadata_label(metadata, "Last Played"),
            Some(("2024-03-09", Tone::Neutral))
        );
        assert_eq!(
            metadata_label(metadata, "Library Folder"),
            Some(("D:/SteamLibrary", Tone::Muted))
        );
        assert_eq!(
            metadata_label(metadata, "AppID"),
            Some(("1245620", Tone::Neutral))
        );
        assert_eq!(
            metadata_label(metadata, "Play Time"),
            Some(("42.6 hours", Tone::Accent))
        );
        let tags = metadata_tags(metadata, "Tags").expect("tags metadata");
        assert_eq!(tags.len(), 6);
        assert_eq!(
            tags.iter()
                .filter_map(|tag| tag.tag.as_deref())
                .collect::<Vec<_>>(),
            vec![
                "Action",
                "RPG",
                "Single-player",
                "Steam Achievements",
                "Full controller support",
                "Steam Cloud"
            ]
        );
        assert_eq!(tags[0].tone, Tone::Accent);
        assert_eq!(tags[1].tone, Tone::Success);
        assert_eq!(tags[2].tone, Tone::Neutral);
        let detail_actions = detail.actions.as_ref().expect("detail actions");
        assert_eq!(
            action_ids(detail_actions),
            vec![
                "launch",
                "view-in-library",
                "store",
                "copy-appid",
                "browse-files",
                "uninstall",
                "back"
            ]
        );
        let view_in_library = &detail_actions.sections[0].actions[1];
        assert_eq!(view_in_library.title, "View in library");
        assert_eq!(
            view_in_library.kind,
            ActionKind::OpenUri {
                uri: "steam://nav/games/details/1245620".to_string()
            }
        );
        let store = detail_actions.sections[0].actions[2].clone();
        assert_eq!(store.title, "View on Steam Store");
        assert_eq!(
            store.kind,
            ActionKind::OpenUri {
                uri: "steam://store/1245620".to_string()
            }
        );
        let browse = &detail_actions.sections[0].actions[4];
        assert_eq!(browse.title, "Browse Files");
        assert_eq!(
            browse.kind,
            ActionKind::OpenUri {
                uri: "file:///D:/SteamLibrary/steamapps/common/Elden%20Ring".to_string()
            }
        );
        let uninstall = &detail_actions.sections[0].actions[5];
        assert_eq!(uninstall.tone, Tone::Danger);
        let confirm = uninstall.confirm.as_ref().expect("uninstall confirm");
        assert!(confirm.destructive);
        let back = detail_actions
            .sections
            .iter()
            .flat_map(|section| section.actions.iter())
            .find(|action| action.id == "back")
            .expect("detail back action");
        assert_eq!(back.kind, ActionKind::Pop);
        assert_eq!(back.shortcut.as_deref(), Some("Esc"));

        let popped = harness.call_ok(
            methods::EVENT_NAV_POPPED,
            json!({
                "command_id": "library",
                "popped_view_id": "detail-1245620",
                "active_view_id": "library"
            }),
        );
        assert!(popped.is_null());

        let back_frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::EVENT_ACTION_INVOKED,
            json!({
                "command_id": "library",
                "view_id": "detail-1245620",
                "item_id": "1245620",
                "action_id": "back",
                "payload": null
            }),
        ))
        .expect("back frame");
        assert_eq!(back_frame.nav, NavDirective::Pop);

        let sync_result: IndexSyncResult = serde_json::from_value(harness.call_ok(
            methods::COMMAND_INDEX_SYNC,
            json!({ "command_id": "sync-library" }),
        ))
        .expect("index sync result");
        assert_eq!(sync_result.count, 3);
        assert_eq!(harness.fake.index_attempts, 2);
        assert_eq!(harness.fake.index_entries.len(), 2);
        assert_eq!(harness.fake.index_entries[0], harness.fake.index_entries[1]);
        assert_game_index_entries(&harness.fake.index_entries[1]);

        let outcome: CommandOutcome = serde_json::from_value(harness.call_ok(
            methods::COMMAND_NO_VIEW,
            json!({ "command_id": "open-steam", "arguments": null }),
        ))
        .expect("open steam outcome");
        assert!(outcome.close_overlay);
        let toast = outcome.toast.expect("open steam toast");
        assert_eq!(toast.style, ToastStyle::Success);
        assert!(!toast.title.is_empty());

        let shutdown = harness.call_ok(methods::SHUTDOWN, Value::Null);
        assert!(shutdown.is_null());
        let (_, result, fake) = harness.finish();
        assert!(result.is_ok(), "run_io failed: {result:?}");
        assert_eq!(fake.opened_uris, vec!["steam://open/main".to_string()]);
        assert_eq!(fake.index_entries.len(), 2);
    }

    #[test]
    fn automatic_index_failure_does_not_fail_open_library() {
        let mut fake = sample_fake_host();
        fake.index_error = Some("index store unavailable".to_string());
        let mut harness = Harness::spawn(fake);
        harness.initialize();

        let grid = expect_grid(
            serde_json::from_value(harness.call_ok(
                methods::COMMAND_OPEN,
                json!({ "command_id": "library", "query": "", "arguments": null }),
            ))
            .expect("library frame"),
        );
        assert_eq!(
            item_titles(&grid),
            vec!["Elden Ring", "Portal 2", "Team Fortress 2"]
        );
        assert_eq!(harness.fake.index_attempts, 1);
        assert!(harness.fake.index_entries.is_empty());

        harness.call_ok(methods::SHUTDOWN, Value::Null);
        let (_, result, fake) = harness.finish();
        assert!(result.is_ok(), "run_io failed: {result:?}");
        assert_eq!(fake.index_attempts, 1);
        assert!(fake.index_entries.is_empty());
    }

    fn detail_view_from_frame(frame: RenderFrame) -> DetailView {
        match frame.view.expect("frame should contain a view") {
            View::Detail(detail) => detail,
            other => panic!("expected detail view, got {other:?}"),
        }
    }

    #[test]
    fn final_detail_frame_pushes_when_loading_emit_failed() {
        let app = SteamApp {
            appid: 42,
            name: "Test Game".to_string(),
            installdir: "Test Game".to_string(),
            size_on_disk: 0,
            last_played: 0,
            state_flags: 4,
            kind: crate::steam::SteamAppKind::Game,
            library_folder: "C:/Steam".to_string(),
        };

        let pushed = final_detail_frame(false, None, &app, None);
        assert_eq!(pushed.nav, NavDirective::Push);
        assert_eq!(detail_view_from_frame(pushed).id, "detail-42");

        let replaced = final_detail_frame(true, None, &app, None);
        assert_eq!(replaced.nav, NavDirective::Replace);
        assert_eq!(detail_view_from_frame(replaced).id, "detail-42");
    }

    #[test]
    fn view_details_cache_miss_emits_loading_push_fetches_and_caches() {
        let mut fake = sample_fake_host();
        let details_url = store::appdetails_url(1_245_620);
        let reviews_url = store::appreviews_url(1_245_620);
        fake.set_http_response(&details_url, 200, APP_DETAILS_BODY);
        fake.set_http_response(&reviews_url, 200, APP_REVIEWS_BODY);
        let mut harness = Harness::spawn(fake);
        harness.initialize();
        open_library(&mut harness);
        harness.events.clear();
        harness.notifications.clear();
        harness.fake.http_requests.clear();

        let detail_frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::EVENT_ACTION_INVOKED,
            json!({
                "command_id": "library",
                "view_id": "library",
                "item_id": "1245620",
                "action_id": "view-details",
                "payload": { "appid": 1245620 }
            }),
        ))
        .expect("detail frame");

        assert_eq!(
            harness.events,
            vec![
                "request:host.cache_get".to_string(),
                "notification:ui.render".to_string(),
                "request:host.http_fetch".to_string(),
                "request:host.http_fetch".to_string(),
                "request:host.cache_set".to_string(),
            ]
        );
        assert_eq!(harness.notifications.len(), 1);
        let (method, params) = &harness.notifications[0];
        assert_eq!(method, methods::UI_RENDER);
        let loading_frame: RenderFrame =
            serde_json::from_value(params.clone()).expect("loading frame");
        assert_eq!(loading_frame.nav, NavDirective::Push);
        let loading = detail_view_from_frame(loading_frame);
        assert!(loading.is_loading);
        assert_eq!(loading.title, "Elden Ring");
        assert_eq!(
            loading
                .content
                .image
                .as_ref()
                .expect("loading hero image")
                .source,
            IconSource::File("C:/Steam/appcache/librarycache/1245620/library_hero.jpg".to_string())
        );
        let loading_markdown = loading
            .content
            .markdown
            .as_deref()
            .expect("loading markdown");
        assert!(loading_markdown.contains("# Elden Ring"));
        assert!(loading_markdown.contains("Installed locally in Steam at `D:/SteamLibrary`."));
        assert!(!loading_markdown.contains("## Highlights"));
        assert_eq!(
            metadata_label(&loading.content.metadata, "Play Time"),
            Some(("42.6 hours", Tone::Accent))
        );
        assert_eq!(metadata_label(&loading.content.metadata, "Developer"), None);
        assert_eq!(
            metadata_label(&loading.content.metadata, "User Score"),
            None
        );
        assert_eq!(metadata_tags(&loading.content.metadata, "Tags"), None);

        assert_eq!(detail_frame.nav, NavDirective::Replace);
        let detail = detail_view_from_frame(detail_frame);
        assert!(!detail.is_loading);
        assert_eq!(
            detail
                .content
                .image
                .as_ref()
                .expect("detail hero image")
                .source,
            IconSource::File("C:/Steam/appcache/librarycache/1245620/library_hero.jpg".to_string())
        );
        let markdown = detail.content.markdown.as_deref().expect("detail markdown");
        assert!(markdown.starts_with("# Elden Ring\n\n"));
        assert!(markdown.contains("Rise, Tarnished & become Elden Lord."));
        assert!(markdown.contains("## Highlights"));
        assert!(markdown.contains("- Single-player"));
        assert!(markdown.contains("- Steam Cloud"));
        assert!(markdown.contains("- Action"));
        assert!(!markdown.contains("- RPG"));
        assert!(markdown.contains("## Installation"));
        assert!(markdown.contains("- Installed in `D:/SteamLibrary`"));
        assert!(markdown.contains("- AppID `1245620`"));
        assert!(markdown.contains("- Size on disk: 70.0 GB"));

        let metadata = &detail.content.metadata;
        assert_eq!(
            metadata_label(metadata, "Developer"),
            Some(("FromSoftware Inc.", Tone::Accent))
        );
        assert_eq!(
            metadata_label(metadata, "Release"),
            Some(("25 Feb, 2022", Tone::Neutral))
        );
        assert_eq!(
            metadata_label(metadata, "User Score"),
            Some(("92% Very Positive", Tone::Success))
        );
        assert_eq!(
            metadata_label(metadata, "Play Time"),
            Some(("42.6 hours", Tone::Accent))
        );
        let tags = metadata_tags(metadata, "Tags").expect("tags metadata");
        assert_eq!(tags.len(), 6);
        assert_eq!(tags[0].tone, Tone::Accent);
        assert_eq!(tags[1].tone, Tone::Success);
        assert_eq!(tags[2].tone, Tone::Neutral);
        assert!(
            metadata
                .iter()
                .any(|item| matches!(item, MetadataItem::Separator))
        );
        assert_eq!(
            metadata_link(metadata, "Store Page"),
            Some((
                "Open Steam store page",
                "https://store.steampowered.com/app/1245620"
            ))
        );
        assert_eq!(
            metadata_label(metadata, "Size on Disk"),
            Some(("70.0 GB", Tone::Neutral))
        );
        assert_eq!(
            metadata_label(metadata, "Last Played"),
            Some(("2024-03-09", Tone::Neutral))
        );
        assert_eq!(
            metadata_label(metadata, "Library Folder"),
            Some(("D:/SteamLibrary", Tone::Muted))
        );
        assert_eq!(
            metadata_label(metadata, "AppID"),
            Some(("1245620", Tone::Neutral))
        );

        assert_eq!(harness.fake.http_requests.len(), 2);
        assert_eq!(harness.fake.http_requests[0].method, "GET");
        assert_eq!(harness.fake.http_requests[0].url, details_url);
        assert_eq!(harness.fake.http_requests[0].timeout_ms, Some(5_000));
        assert_eq!(harness.fake.http_requests[1].method, "GET");
        assert_eq!(harness.fake.http_requests[1].url, reviews_url);
        assert_eq!(harness.fake.http_requests[1].timeout_ms, Some(5_000));
        assert_eq!(harness.fake.cache_writes.len(), 1);
        let write = &harness.fake.cache_writes[0];
        assert_eq!(write.key, "store:v1:1245620");
        assert_eq!(write.ttl_secs, 604_800);
        assert_eq!(
            harness.fake.cache.get("store:v1:1245620"),
            Some(&write.value)
        );
        let cached: StoreEnrichment =
            serde_json::from_str(&write.value).expect("cached enrichment JSON");
        assert_eq!(cached, sample_enrichment());

        harness.call_ok(methods::SHUTDOWN, Value::Null);
        let (_, result, _) = harness.finish();
        assert!(result.is_ok(), "run_io failed: {result:?}");
    }

    #[test]
    fn view_details_cache_hit_skips_http_fetch() {
        let mut fake = sample_fake_host();
        fake.cache.insert(
            store::cache_key(1_245_620),
            serde_json::to_string(&sample_enrichment()).expect("serialize enrichment"),
        );
        let mut harness = Harness::spawn(fake);
        harness.initialize();
        open_library(&mut harness);
        harness.events.clear();
        harness.notifications.clear();
        harness.fake.http_requests.clear();

        let detail_frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::EVENT_ACTION_INVOKED,
            json!({
                "command_id": "library",
                "view_id": "library",
                "item_id": "1245620",
                "action_id": "view-details",
                "payload": { "appid": 1245620 }
            }),
        ))
        .expect("detail frame");

        assert_eq!(detail_frame.nav, NavDirective::Push);
        let detail = detail_view_from_frame(detail_frame);
        assert!(!detail.is_loading);
        assert_eq!(
            metadata_label(&detail.content.metadata, "Developer"),
            Some(("FromSoftware Inc.", Tone::Accent))
        );
        assert_eq!(
            metadata_label(&detail.content.metadata, "User Score"),
            Some(("92% Very Positive", Tone::Success))
        );
        assert_eq!(harness.events, vec!["request:host.cache_get".to_string()]);
        assert!(harness.notifications.is_empty());
        assert!(harness.fake.http_requests.is_empty());
        assert!(harness.fake.cache_writes.is_empty());

        harness.call_ok(methods::SHUTDOWN, Value::Null);
        let (_, result, _) = harness.finish();
        assert!(result.is_ok(), "run_io failed: {result:?}");
    }

    #[test]
    fn view_details_offline_falls_back_to_local_metadata() {
        let mut harness = Harness::spawn(sample_fake_host());
        harness.initialize();
        open_library(&mut harness);
        harness.events.clear();
        harness.notifications.clear();
        harness.fake.http_requests.clear();

        let detail_frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::EVENT_ACTION_INVOKED,
            json!({
                "command_id": "library",
                "view_id": "library",
                "item_id": "1245620",
                "action_id": "view-details",
                "payload": { "appid": 1245620 }
            }),
        ))
        .expect("offline detail frame");

        assert_eq!(detail_frame.nav, NavDirective::Replace);
        let detail = detail_view_from_frame(detail_frame);
        assert!(!detail.is_loading);
        assert_eq!(
            detail
                .content
                .image
                .as_ref()
                .expect("detail hero image")
                .source,
            IconSource::File("C:/Steam/appcache/librarycache/1245620/library_hero.jpg".to_string())
        );
        let markdown = detail.content.markdown.as_deref().expect("detail markdown");
        assert!(markdown.contains("# Elden Ring"));
        assert!(markdown.contains("Installed locally in Steam at `D:/SteamLibrary`."));
        assert!(!markdown.contains("## Highlights"));
        assert!(markdown.contains("## Installation"));
        let metadata = &detail.content.metadata;
        assert_eq!(metadata_label(metadata, "Developer"), None);
        assert_eq!(metadata_label(metadata, "User Score"), None);
        assert_eq!(metadata_tags(metadata, "Tags"), None);
        assert_eq!(
            metadata_label(metadata, "Play Time"),
            Some(("42.6 hours", Tone::Accent))
        );
        assert_eq!(
            metadata_label(metadata, "Size on Disk"),
            Some(("70.0 GB", Tone::Neutral))
        );
        assert_eq!(
            metadata_label(metadata, "AppID"),
            Some(("1245620", Tone::Neutral))
        );

        assert_eq!(harness.notifications.len(), 1);
        assert_eq!(
            harness.events,
            vec![
                "request:host.cache_get".to_string(),
                "notification:ui.render".to_string(),
                "request:host.http_fetch".to_string(),
                "request:host.http_fetch".to_string(),
            ]
        );
        assert_eq!(harness.fake.http_requests.len(), 2);
        assert!(harness.fake.cache_writes.is_empty());
        assert!(harness.fake.cache.is_empty());

        harness.call_ok(methods::SHUTDOWN, Value::Null);
        let (_, result, _) = harness.finish();
        assert!(result.is_ok(), "run_io failed: {result:?}");
    }

    #[test]
    fn view_details_partial_store_failure_keeps_available_enrichment() {
        let mut fake = sample_fake_host();
        let details_url = store::appdetails_url(1_245_620);
        let reviews_url = store::appreviews_url(1_245_620);
        fake.set_http_response(&details_url, 503, "service unavailable");
        fake.set_http_response(&reviews_url, 200, APP_REVIEWS_BODY);
        let mut harness = Harness::spawn(fake);
        harness.initialize();
        open_library(&mut harness);
        harness.events.clear();
        harness.notifications.clear();
        harness.fake.http_requests.clear();

        let detail_frame: RenderFrame = serde_json::from_value(harness.call_ok(
            methods::EVENT_ACTION_INVOKED,
            json!({
                "command_id": "library",
                "view_id": "library",
                "item_id": "1245620",
                "action_id": "view-details",
                "payload": { "appid": 1245620 }
            }),
        ))
        .expect("partial detail frame");

        assert_eq!(detail_frame.nav, NavDirective::Replace);
        let detail = detail_view_from_frame(detail_frame);
        assert!(!detail.is_loading);
        let metadata = &detail.content.metadata;
        assert_eq!(metadata_label(metadata, "Developer"), None);
        assert_eq!(
            metadata_label(metadata, "User Score"),
            Some(("92% Very Positive", Tone::Success))
        );
        assert_eq!(metadata_tags(metadata, "Tags"), None);
        assert!(
            detail
                .content
                .markdown
                .as_deref()
                .expect("detail markdown")
                .contains("Installed locally in Steam at `D:/SteamLibrary`.")
        );
        assert_eq!(harness.fake.http_requests.len(), 2);
        assert_eq!(harness.fake.cache_writes.len(), 1);
        let cached: StoreEnrichment =
            serde_json::from_str(&harness.fake.cache_writes[0].value).expect("cached JSON");
        assert_eq!(cached.review_percent, Some(92));
        assert_eq!(cached.review_desc.as_deref(), Some("Very Positive"));
        assert_eq!(cached.developers, Vec::<String>::new());
        assert_eq!(
            harness.events,
            vec![
                "request:host.cache_get".to_string(),
                "notification:ui.render".to_string(),
                "request:host.http_fetch".to_string(),
                "request:host.http_fetch".to_string(),
                "request:host.cache_set".to_string(),
            ]
        );

        harness.call_ok(methods::SHUTDOWN, Value::Null);
        let (_, result, _) = harness.finish();
        assert!(result.is_ok(), "run_io failed: {result:?}");
    }

    #[test]
    fn manifest_declares_steam_icon_asset() {
        let manifest = include_str!("../plugin.toml");
        assert!(
            manifest
                .lines()
                .any(|line| line.trim() == r#"icon = "assets/steam.svg""#),
            "plugin.toml should declare the Steam icon"
        );
        let svg = include_str!("../assets/steam.svg");
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains(r#"viewBox="0 0 24 24""#));
        assert!(svg.contains(r##"fill="#ECEAE5""##));
        assert!(svg.contains(r#"d="M11.979 0"#));
    }
}
