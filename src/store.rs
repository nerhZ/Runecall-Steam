//! Keyless Steam Store enrichment, local caching, and HTML text cleanup.

use std::collections::{BTreeMap, HashSet};

use runecall_plugin_sdk::HostClient;
use runecall_plugin_sdk::proto::rpc::HttpFetchParams;
use serde::{Deserialize, Serialize};

pub const STORE_CACHE_TTL_SECS: u64 = 604_800;
pub const STORE_HTTP_TIMEOUT_MS: u64 = 5_000;
pub const DEFAULT_STORE_LANGUAGE: &str = "english";

const STORE_API_BASE: &str = "https://store.steampowered.com";

fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

pub fn normalize_store_language(raw: &str) -> String {
    let language = raw.trim().to_ascii_lowercase();
    if language.is_empty() {
        return DEFAULT_STORE_LANGUAGE.to_string();
    }
    if language
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        language
    } else {
        DEFAULT_STORE_LANGUAGE.to_string()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoreEnrichment {
    pub short_description: Option<String>,
    pub about_description: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub developers: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub publishers: Vec<String>,
    pub release_date: Option<String>,
    pub release_coming_soon: Option<bool>,
    #[serde(deserialize_with = "null_default")]
    pub genres: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub categories: Vec<String>,
    pub system_requirements: Option<String>,
    pub review_percent: Option<u8>,
    pub review_desc: Option<String>,
    pub review_count: Option<u64>,
    pub is_free: Option<bool>,
    pub price_final_formatted: Option<String>,
    pub price_initial_formatted: Option<String>,
    pub price_discount_percent: Option<u8>,
}

impl StoreEnrichment {
    pub fn is_useful(&self) -> bool {
        self.short_description
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
            || self
                .about_description
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty())
            || !self.developers.is_empty()
            || !self.publishers.is_empty()
            || self
                .release_date
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty())
            || self.release_coming_soon == Some(true)
            || !self.genres.is_empty()
            || !self.categories.is_empty()
            || self
                .system_requirements
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty())
            || self.review_percent.is_some()
            || self.review_count.is_some_and(|count| count > 0)
            || self
                .review_desc
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty())
            || self.is_free == Some(true)
            || self.price_final_formatted.is_some()
            || self.price_initial_formatted.is_some()
            || self.price_discount_percent.is_some()
    }

    fn merge(&mut self, other: Self) {
        if self.short_description.is_none() {
            self.short_description = other.short_description;
        }
        if self.about_description.is_none() {
            self.about_description = other.about_description;
        }
        if self.developers.is_empty() {
            self.developers = other.developers;
        }
        if self.publishers.is_empty() {
            self.publishers = other.publishers;
        }
        if self.release_date.is_none() {
            self.release_date = other.release_date;
        }
        if self.release_coming_soon.is_none() {
            self.release_coming_soon = other.release_coming_soon;
        }
        if self.genres.is_empty() {
            self.genres = other.genres;
        }
        if self.categories.is_empty() {
            self.categories = other.categories;
        }
        if self.system_requirements.is_none() {
            self.system_requirements = other.system_requirements;
        }
        if self.review_percent.is_none() {
            self.review_percent = other.review_percent;
        }
        if self.review_desc.is_none() {
            self.review_desc = other.review_desc;
        }
        if self.review_count.is_none() {
            self.review_count = other.review_count;
        }
        if self.is_free.is_none() {
            self.is_free = other.is_free;
        }
        if self.price_final_formatted.is_none() {
            self.price_final_formatted = other.price_final_formatted;
        }
        if self.price_initial_formatted.is_none() {
            self.price_initial_formatted = other.price_initial_formatted;
        }
        if self.price_discount_percent.is_none() {
            self.price_discount_percent = other.price_discount_percent;
        }
    }
}

#[cfg(test)]
pub fn cache_key(appid: u64) -> String {
    cache_key_for_language(appid, DEFAULT_STORE_LANGUAGE)
}

pub fn cache_key_for_language(appid: u64, language: &str) -> String {
    format!("store:v3:{}:{}", normalize_store_language(language), appid)
}

#[cfg(test)]
pub fn appdetails_url(appid: u64) -> String {
    appdetails_url_for_language(appid, DEFAULT_STORE_LANGUAGE)
}

pub fn appdetails_url_for_language(appid: u64, language: &str) -> String {
    format!(
        "{STORE_API_BASE}/api/appdetails?appids={appid}&l={}",
        normalize_store_language(language)
    )
}

#[cfg(test)]
pub fn appreviews_url(appid: u64) -> String {
    appreviews_url_for_language(appid, DEFAULT_STORE_LANGUAGE)
}

pub fn appreviews_url_for_language(appid: u64, language: &str) -> String {
    format!(
        "{STORE_API_BASE}/appreviews/{appid}?json=1&num_per_page=0&language={}&purchase_type=all",
        normalize_store_language(language)
    )
}

pub fn load_cached(
    host: &mut HostClient<'_>,
    appid: u64,
    language: &str,
) -> Option<StoreEnrichment> {
    let key = cache_key_for_language(appid, language);
    match host.cache_get(key) {
        Ok(Some(raw)) => match serde_json::from_str::<StoreEnrichment>(&raw) {
            Ok(enrichment) if enrichment.is_useful() => Some(enrichment),
            Ok(_) => None,
            Err(error) => {
                eprintln!("runecall-steam: ignoring malformed store cache for {appid}: {error}");
                None
            }
        },
        Ok(None) => None,
        Err(error) => {
            eprintln!("runecall-steam: store cache read failed for {appid}: {error}");
            None
        }
    }
}

pub fn fetch_and_cache(host: &mut HostClient<'_>, appid: u64, language: &str) -> StoreEnrichment {
    let details = fetch_json(host, &appdetails_url_for_language(appid, language))
        .and_then(|body| parse_appdetails(&body, appid));
    let reviews = fetch_json(host, &appreviews_url_for_language(appid, language))
        .and_then(|body| parse_appreviews(&body));
    let complete = details.is_some() && reviews.is_some();

    let mut enrichment = StoreEnrichment::default();
    if let Some(details) = details {
        enrichment.merge(details);
    }
    if let Some(reviews) = reviews {
        enrichment.merge(reviews);
    }

    // A partial response is useful for the current frame, but must not suppress
    // retries of the failed endpoint for the full cache TTL.
    if complete && enrichment.is_useful() {
        match serde_json::to_string(&enrichment) {
            Ok(json) => {
                if let Err(error) = host.cache_set(
                    cache_key_for_language(appid, language),
                    json,
                    STORE_CACHE_TTL_SECS,
                ) {
                    eprintln!("runecall-steam: failed to cache store data for {appid}: {error}");
                }
            }
            Err(error) => {
                eprintln!("runecall-steam: failed to serialize store data for {appid}: {error}");
            }
        }
    }
    enrichment
}

fn fetch_json(host: &mut HostClient<'_>, url: &str) -> Option<String> {
    let params = HttpFetchParams {
        method: "GET".to_string(),
        url: url.to_string(),
        headers: BTreeMap::new(),
        body: None,
        timeout_ms: Some(STORE_HTTP_TIMEOUT_MS),
    };
    match host.http_fetch(params) {
        Ok(result) if (200..300).contains(&result.status) => Some(result.body),
        Ok(result) => {
            eprintln!(
                "runecall-steam: store request returned HTTP {} for {url}",
                result.status
            );
            None
        }
        Err(error) => {
            eprintln!("runecall-steam: store request failed for {url}: {error}");
            None
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AppDetailsEnvelope {
    success: bool,
    data: Option<AppDetailsData>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AppDetailsData {
    short_description: Option<String>,
    detailed_description: Option<String>,
    about_the_game: Option<String>,
    #[serde(deserialize_with = "null_default")]
    developers: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    publishers: Vec<String>,
    release_date: Option<ReleaseDate>,
    #[serde(deserialize_with = "null_default")]
    genres: Vec<NamedValue>,
    #[serde(deserialize_with = "null_default")]
    categories: Vec<NamedValue>,
    windows_requirement: Option<SystemRequirement>,
    mac_requirement: Option<SystemRequirement>,
    linux_requirement: Option<SystemRequirement>,
    is_free: Option<bool>,
    price_overview: Option<PriceOverview>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ReleaseDate {
    date: Option<String>,
    coming_soon: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SystemRequirement {
    minimum: Option<String>,
    recommended: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PriceOverview {
    final_formatted: Option<String>,
    initial_formatted: Option<String>,
    discount_percent: Option<u8>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct NamedValue {
    description: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AppReviewsEnvelope {
    success: u8,
    query_summary: Option<QuerySummary>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct QuerySummary {
    review_score_desc: Option<String>,
    total_positive: Option<u64>,
    total_reviews: Option<u64>,
}

fn requirement_text(requirement: &SystemRequirement) -> Option<String> {
    let minimum = requirement.minimum.as_deref().and_then(clean_html_blocks);
    let recommended = requirement
        .recommended
        .as_deref()
        .and_then(clean_html_blocks);
    match (minimum, recommended) {
        (Some(minimum), Some(recommended)) => Some(format!(
            "Minimum:\n{minimum}\n\nRecommended:\n{recommended}"
        )),
        (Some(minimum), None) => Some(format!("Minimum:\n{minimum}")),
        (None, Some(recommended)) => Some(format!("Recommended:\n{recommended}")),
        (None, None) => None,
    }
}

fn system_requirements_text(data: &AppDetailsData) -> Option<String> {
    let mut sections = Vec::new();
    for (platform, requirement) in [
        ("Windows", data.windows_requirement.as_ref()),
        ("macOS", data.mac_requirement.as_ref()),
        ("Linux", data.linux_requirement.as_ref()),
    ] {
        let Some(requirement) = requirement else {
            continue;
        };
        if let Some(text) = requirement_text(requirement) {
            sections.push(format!("{platform}:\n{text}"));
        }
    }
    (!sections.is_empty()).then(|| sections.join("\n\n"))
}

pub fn parse_appdetails(body: &str, appid: u64) -> Option<StoreEnrichment> {
    let parsed: BTreeMap<String, AppDetailsEnvelope> = serde_json::from_str(body).ok()?;
    let envelope = parsed.get(&appid.to_string())?;
    if !envelope.success {
        return None;
    }
    let data = envelope.data.as_ref()?;

    let short_description = data.short_description.as_deref().and_then(clean_html_text);
    let about_description = data
        .detailed_description
        .as_deref()
        .and_then(clean_html_blocks)
        .or_else(|| data.about_the_game.as_deref().and_then(clean_html_blocks));
    let developers = clean_names(data.developers.iter().cloned());
    let publishers = clean_names(data.publishers.iter().cloned());
    let release_date = data
        .release_date
        .as_ref()
        .and_then(|release| release.date.as_deref())
        .and_then(trimmed_non_empty);
    let release_coming_soon = data
        .release_date
        .as_ref()
        .and_then(|release| release.coming_soon);
    let genres = clean_names(
        data.genres
            .iter()
            .filter_map(|genre| genre.description.clone()),
    );
    let categories = clean_names(
        data.categories
            .iter()
            .filter_map(|category| category.description.clone()),
    );
    let system_requirements = system_requirements_text(data);
    let price = data.price_overview.as_ref();

    Some(StoreEnrichment {
        short_description,
        about_description,
        developers,
        publishers,
        release_date,
        release_coming_soon,
        genres,
        categories,
        system_requirements,
        is_free: data.is_free,
        price_final_formatted: price.and_then(|price| price.final_formatted.clone()),
        price_initial_formatted: price.and_then(|price| price.initial_formatted.clone()),
        price_discount_percent: price.and_then(|price| price.discount_percent),
        ..StoreEnrichment::default()
    })
}

pub fn parse_appreviews(body: &str) -> Option<StoreEnrichment> {
    let envelope: AppReviewsEnvelope = serde_json::from_str(body).ok()?;
    if envelope.success == 0 {
        return None;
    }
    let summary = envelope.query_summary?;
    let total_reviews = summary.total_reviews.unwrap_or(0);
    let positive = summary.total_positive.unwrap_or(0);
    let review_percent = positive
        .saturating_mul(100)
        .checked_div(total_reviews)
        .map(|percent| percent.min(100) as u8);
    let review_desc = summary
        .review_score_desc
        .as_deref()
        .and_then(trimmed_non_empty);

    Some(StoreEnrichment {
        review_percent,
        review_desc,
        review_count: summary.total_reviews,
        ..StoreEnrichment::default()
    })
}

pub fn clean_html_text(raw: &str) -> Option<String> {
    let stripped = strip_html_tags(raw);
    let decoded = decode_html_entities(&stripped);
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then_some(collapsed)
}

pub fn clean_html_blocks(raw: &str) -> Option<String> {
    let stripped = strip_html_tags_with_separator(raw, "\n");
    let decoded = decode_html_entities(&stripped);
    let mut lines = Vec::new();
    for line in decoded.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.is_empty() {
            lines.push(line);
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn strip_html_tags(input: &str) -> String {
    strip_html_tags_with_separator(input, " ")
}

fn strip_html_tags_with_separator(input: &str, block_separator: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(tag_start) = rest.find('<') {
        output.push_str(&rest[..tag_start]);
        let after_open = &rest[tag_start + 1..];
        let first = after_open.chars().next();
        let is_tag_candidate = match first {
            Some(ch) if ch.is_ascii_alphabetic() || ch == '!' || ch == '?' => true,
            Some('/') => after_open[1..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic()),
            _ => false,
        };
        if is_tag_candidate && let Some(tag_end) = find_tag_end(after_open) {
            let tag_body = &after_open[..tag_end];
            if html_tag_name(tag_body).as_deref().is_some_and(is_block_tag) {
                output.push_str(block_separator);
            }
            rest = &after_open[tag_end + 1..];
        } else {
            output.push('<');
            rest = after_open;
        }
    }
    output.push_str(rest);
    output
}

fn find_tag_end(input: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, ch) in input.char_indices() {
        match quote {
            Some(active) if ch == active => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some(index),
            None => {}
        }
    }
    None
}

fn html_tag_name(tag_body: &str) -> Option<String> {
    let trimmed = tag_body.trim_start();
    let trimmed = trimmed.strip_prefix('/').unwrap_or(trimmed).trim_start();
    let name: String = trimmed
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric())
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(name.to_ascii_lowercase())
    }
}

fn is_block_tag(name: &str) -> bool {
    matches!(
        name,
        "br" | "p"
            | "div"
            | "li"
            | "ul"
            | "ol"
            | "tr"
            | "td"
            | "th"
            | "table"
            | "hr"
            | "blockquote"
            | "pre"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    )
}

fn decode_html_entities(input: &str) -> String {
    input
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn clean_names(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_ascii_lowercase()) {
            names.push(trimmed.to_string());
        }
    }
    names
}

fn trimmed_non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_appdetails_and_cleans_html_entities() {
        let body = r#"
        {
            "1245620": {
                "success": true,
                "data": {
                    "short_description": "<strong>Rise, Tarnished</strong> &amp; become Elden Lord.<br>Explore &quot;The Lands Between&quot; &#39;now&#39; &lt;3&gt; &nbsp; ok",
                    "developers": ["FromSoftware Inc.", " ", "FromSoftware Inc."],
                    "publishers": ["Bandai Namco Entertainment"],
                    "release_date": { "coming_soon": false, "date": "25 Feb, 2022" },
                    "genres": [
                        { "id": "1", "description": "Action" },
                        { "id": "3", "description": "RPG" }
                    ],
                    "categories": [
                        { "id": "2", "description": "Single-player" },
                        { "id": "23", "description": "Steam Cloud" }
                    ]
                }
            }
        }
        "#;
        let parsed = parse_appdetails(body, 1_245_620).expect("valid appdetails");
        assert_eq!(
            parsed.short_description.as_deref(),
            Some("Rise, Tarnished & become Elden Lord. Explore \"The Lands Between\" 'now' <3> ok")
        );
        assert_eq!(parsed.developers, vec!["FromSoftware Inc."]);
        assert_eq!(parsed.publishers, vec!["Bandai Namco Entertainment"]);
        assert_eq!(parsed.release_date.as_deref(), Some("25 Feb, 2022"));
        assert_eq!(parsed.genres, vec!["Action", "RPG"]);
        assert_eq!(parsed.categories, vec!["Single-player", "Steam Cloud"]);
        assert_eq!(parsed.review_percent, None);
        assert_eq!(parsed.review_desc, None);
        assert!(parsed.is_useful());
    }

    #[test]
    fn appdetails_handles_success_false_missing_fields_and_malformed_json() {
        let failed =
            r#"{ "1245620": { "success": false, "data": { "short_description": "ignored" } } }"#;
        assert_eq!(parse_appdetails(failed, 1_245_620), None);

        let missing = r#"{ "1245620": { "success": true, "data": {} } }"#;
        assert_eq!(
            parse_appdetails(missing, 1_245_620),
            Some(StoreEnrichment::default())
        );
        assert!(!StoreEnrichment::default().is_useful());

        let partial = r#"{ "1245620": { "success": true, "data": { "developers": ["Valve"] } } }"#;
        let parsed = parse_appdetails(partial, 1_245_620).expect("partial appdetails");
        assert_eq!(parsed.developers, vec!["Valve"]);
        assert_eq!(parsed.short_description, None);
        assert!(parsed.is_useful());

        let wrong_id = r#"{ "620": { "success": true, "data": { "developers": ["Valve"] } } }"#;
        assert_eq!(parse_appdetails(wrong_id, 1_245_620), None);

        assert_eq!(parse_appdetails("not json", 1_245_620), None);
        assert_eq!(parse_appdetails("{", 1_245_620), None);

        let no_data = r#"{ "1245620": { "success": true } }"#;
        assert_eq!(parse_appdetails(no_data, 1_245_620), None);
    }

    #[test]
    fn parses_appreviews_percent_desc_and_zero_reviews() {
        let body = r#"
        {
            "success": 1,
            "query_summary": {
                "review_score_desc": "Very Positive",
                "total_positive": 92,
                "total_reviews": 100
            }
        }
        "#;
        let parsed = parse_appreviews(body).expect("valid reviews");
        assert_eq!(parsed.review_percent, Some(92));
        assert_eq!(parsed.review_desc.as_deref(), Some("Very Positive"));
        assert_eq!(parsed.review_count, Some(100));
        assert_eq!(parsed.short_description, None);

        let zero = r#"
        {
            "success": 1,
            "query_summary": {
                "review_score_desc": "",
                "total_positive": 0,
                "total_reviews": 0
            }
        }
        "#;
        let parsed = parse_appreviews(zero).expect("zero reviews still parse");
        assert_eq!(parsed.review_percent, None);
        assert_eq!(parsed.review_desc, None);
        assert!(!parsed.is_useful());

        let failed = r#"{ "success": 0, "query_summary": { "review_score_desc": "Mixed", "total_positive": 1, "total_reviews": 10 } }"#;
        assert_eq!(parse_appreviews(failed), None);
        assert_eq!(parse_appreviews("not json"), None);

        let missing_summary = r#"{ "success": 1 }"#;
        assert_eq!(parse_appreviews(missing_summary), None);
    }

    #[test]
    fn parses_extended_details_and_preserves_block_text() {
        let body = r#"{
            "42": {
                "success": true,
                "data": {
                    "detailed_description": "<p>First paragraph.</p><p>Second paragraph.</p>",
                    "release_date": { "coming_soon": true, "date": "1 Jan, 2027" },
                    "windows_requirement": {
                        "minimum": "<strong>OS:</strong> Windows 10",
                        "recommended": "<strong>OS:</strong> Windows 11"
                    },
                    "is_free": false,
                    "price_overview": {
                        "initial_formatted": "$20.00",
                        "final_formatted": "$10.00",
                        "discount_percent": 50
                    }
                }
            }
        }"#;
        let parsed = parse_appdetails(body, 42).expect("extended appdetails");
        assert_eq!(
            parsed.about_description.as_deref(),
            Some("First paragraph.\nSecond paragraph.")
        );
        assert_eq!(parsed.release_coming_soon, Some(true));
        assert_eq!(
            parsed.system_requirements.as_deref(),
            Some("Windows:\nMinimum:\nOS: Windows 10\n\nRecommended:\nOS: Windows 11")
        );
        assert_eq!(parsed.is_free, Some(false));
        assert_eq!(parsed.price_initial_formatted.as_deref(), Some("$20.00"));
        assert_eq!(parsed.price_final_formatted.as_deref(), Some("$10.00"));
        assert_eq!(parsed.price_discount_percent, Some(50));
        assert_eq!(
            clean_html_blocks("<p>One</p><p>Two<br>Three</p>").as_deref(),
            Some("One\nTwo\nThree")
        );
    }

    #[test]
    fn html_cleanup_preserves_entities_without_double_decoding() {
        assert_eq!(
            clean_html_text("  <p>Hello&nbsp;<b>world</b></p> &amp;lt; ").as_deref(),
            Some("Hello world &lt;")
        );
        assert_eq!(
            clean_html_text("<i>A</i> &apos;quoted&apos; &quot;text&quot;").as_deref(),
            Some("A 'quoted' \"text\"")
        );
        assert_eq!(clean_html_text("<br>  <br/>"), None);
        assert_eq!(
            clean_html_text("plain < text"),
            Some("plain < text".to_string())
        );
    }

    #[test]
    fn html_cleanup_handles_inline_tags_plain_angle_brackets_and_quoted_attributes() {
        assert_eq!(
            clean_html_text("<strong>Episode</strong>: One").as_deref(),
            Some("Episode: One")
        );
        assert_eq!(
            clean_html_text("<p>Hello</p><p>World</p>").as_deref(),
            Some("Hello World")
        );
        assert_eq!(
            clean_html_text("Use 1 < 2 > 0").as_deref(),
            Some("Use 1 < 2 > 0")
        );
        assert_eq!(
            clean_html_text("1 < 2 and 3 > 2").as_deref(),
            Some("1 < 2 and 3 > 2")
        );
        assert_eq!(
            clean_html_text(r#"<a title="a > b">Link</a> text"#).as_deref(),
            Some("Link text")
        );
        assert_eq!(clean_html_text("a </2> b").as_deref(), Some("a </2> b"));
        assert_eq!(
            clean_html_text("<strong>Rise</strong> &amp; shine").as_deref(),
            Some("Rise & shine")
        );
    }

    #[test]
    fn null_arrays_and_language_specific_cache_keys_are_supported() {
        let body = r#"{
            "1245620": {
                "success": true,
                "data": {
                    "developers": null,
                    "publishers": null,
                    "genres": null,
                    "categories": null
                }
            }
        }"#;
        let parsed = parse_appdetails(body, 1_245_620).expect("null arrays are valid");
        assert!(parsed.developers.is_empty());
        assert!(parsed.publishers.is_empty());
        assert!(parsed.genres.is_empty());
        assert!(parsed.categories.is_empty());

        let cached: StoreEnrichment = serde_json::from_str(
            r#"{"developers":null,"publishers":null,"genres":null,"categories":null}"#,
        )
        .expect("null cached arrays are valid");
        assert!(cached.developers.is_empty());

        assert_eq!(
            cache_key_for_language(1_245_620, "French"),
            "store:v3:french:1245620"
        );
        assert_eq!(
            appdetails_url_for_language(1_245_620, "french"),
            "https://store.steampowered.com/api/appdetails?appids=1245620&l=french"
        );
        assert_eq!(
            appreviews_url_for_language(1_245_620, "french"),
            "https://store.steampowered.com/appreviews/1245620?json=1&num_per_page=0&language=french&purchase_type=all"
        );
        assert_eq!(normalize_store_language(" bad language "), "english");
    }

    #[test]
    fn urls_and_cache_key_match_store_api_contract() {
        assert_eq!(cache_key(1_245_620), "store:v3:english:1245620");
        assert_eq!(
            appdetails_url(1_245_620),
            "https://store.steampowered.com/api/appdetails?appids=1245620&l=english"
        );
        assert_eq!(
            appreviews_url(1_245_620),
            "https://store.steampowered.com/appreviews/1245620?json=1&num_per_page=0&language=english&purchase_type=all"
        );
        assert_eq!(STORE_CACHE_TTL_SECS, 604_800);
        assert_eq!(STORE_HTTP_TIMEOUT_MS, 5_000);
    }
}
