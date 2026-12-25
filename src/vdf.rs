//! Minimal pure-Rust parser for Valve KeyValues (VDF/ACF) text files.

use std::collections::HashMap;
use std::fmt;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VdfObject {
    entries: Vec<(String, VdfValue)>,
}

impl VdfObject {
    pub fn entries(&self) -> &[(String, VdfValue)] {
        &self.entries
    }

    pub fn get_ci(&self, key: &str) -> Option<&VdfValue> {
        self.entries
            .iter()
            .find(|(entry_key, _)| entry_key.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
    }

    pub fn get_str_ci(&self, key: &str) -> Option<&str> {
        match self.get_ci(key) {
            Some(VdfValue::Str(value)) => Some(value.as_str()),
            _ => None,
        }
    }

    pub fn get_object_ci(&self, key: &str) -> Option<&VdfObject> {
        match self.get_ci(key) {
            Some(VdfValue::Object(object)) => Some(object),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VdfValue {
    Str(String),
    Object(VdfObject),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VdfError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl VdfError {
    fn new(line: usize, column: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            column,
            message: message.into(),
        }
    }
}

impl fmt::Display for VdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "VDF parse error at {}:{}: {}",
            self.line, self.column, self.message
        )
    }
}

impl std::error::Error for VdfError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppManifest {
    pub appid: u64,
    pub name: String,
    pub installdir: String,
    pub size_on_disk: u64,
    pub last_played: u64,
    pub state_flags: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcfError {
    Vdf(VdfError),
    MissingAppState,
    MissingField(&'static str),
    EmptyField(&'static str),
    InvalidNumber(&'static str),
}

impl fmt::Display for AcfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vdf(error) => write!(f, "{error}"),
            Self::MissingAppState => write!(f, "manifest is missing the AppState object"),
            Self::MissingField(field) => write!(f, "manifest is missing field '{field}'"),
            Self::EmptyField(field) => write!(f, "manifest field '{field}' is empty"),
            Self::InvalidNumber(field) => {
                write!(f, "manifest field '{field}' is not a valid number")
            }
        }
    }
}

impl std::error::Error for AcfError {}

impl From<VdfError> for AcfError {
    fn from(error: VdfError) -> Self {
        Self::Vdf(error)
    }
}

pub fn parse_vdf(text: &str) -> Result<VdfObject, VdfError> {
    let mut parser = Parser::new(text);
    parser.parse_root()
}

pub fn parse_library_folders(text: &str) -> Result<Vec<String>, VdfError> {
    let root = parse_vdf(text)?;
    let Some(library_root) = root.get_object_ci("libraryfolders") else {
        return Ok(Vec::new());
    };
    let mut paths = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (key, value) in library_root.entries() {
        match value {
            VdfValue::Object(object) => {
                if let Some(path) = object.get_str_ci("path") {
                    push_unique_path(path, &mut paths, &mut seen);
                }
            }
            VdfValue::Str(path) => {
                if is_numeric_key(key) {
                    push_unique_path(path, &mut paths, &mut seen);
                }
            }
        }
    }
    Ok(paths)
}

pub fn parse_app_manifest(text: &str) -> Result<AppManifest, AcfError> {
    let root = parse_vdf(text)?;
    let Some(app_state) = root.get_object_ci("AppState") else {
        return Err(AcfError::MissingAppState);
    };

    let appid = parse_required_u64(app_state, "appid")?;
    let name = parse_required_string(app_state, "name")?;
    let installdir = app_state.get_str_ci("installdir").unwrap_or("").to_string();
    let size_on_disk = parse_optional_u64(app_state, "SizeOnDisk")?;
    let last_played = parse_optional_u64(app_state, "LastPlayed")?;
    let state_flags = parse_optional_u32(app_state, "StateFlags")?;

    Ok(AppManifest {
        appid,
        name,
        installdir,
        size_on_disk,
        last_played,
        state_flags,
    })
}

pub fn parse_playtime_vdf(text: &str) -> Result<HashMap<u64, u64>, VdfError> {
    let root = parse_vdf(text)?;
    let mut playtimes = HashMap::new();
    let Some(store) = root.get_object_ci("UserLocalConfigStore") else {
        return Ok(playtimes);
    };
    let Some(software) = store.get_object_ci("Software") else {
        return Ok(playtimes);
    };
    let Some(valve) = software.get_object_ci("Valve") else {
        return Ok(playtimes);
    };
    let Some(steam) = valve.get_object_ci("Steam") else {
        return Ok(playtimes);
    };
    let Some(apps) = steam.get_object_ci("apps") else {
        return Ok(playtimes);
    };
    for (key, value) in apps.entries() {
        let Ok(appid) = key.trim().parse::<u64>() else {
            continue;
        };
        let VdfValue::Object(app) = value else {
            continue;
        };
        let Some(minutes) = app
            .get_str_ci("Playtime")
            .and_then(|raw| raw.trim().parse::<u64>().ok())
        else {
            continue;
        };
        playtimes.insert(appid, minutes);
    }
    Ok(playtimes)
}

fn is_numeric_key(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|ch| ch.is_ascii_digit())
}

fn push_unique_path(
    path: &str,
    paths: &mut Vec<String>,
    seen: &mut std::collections::HashSet<String>,
) {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return;
    }
    let normalized = trimmed.replace('\\', "/");
    let key = normalized.trim_end_matches('/').to_ascii_lowercase();
    if key.is_empty() || !seen.insert(key) {
        return;
    }
    paths.push(trimmed.to_string());
}

fn parse_required_string(object: &VdfObject, field: &'static str) -> Result<String, AcfError> {
    let Some(value) = object.get_ci(field) else {
        return Err(AcfError::MissingField(field));
    };
    let VdfValue::Str(text) = value else {
        return Err(AcfError::MissingField(field));
    };
    if text.trim().is_empty() {
        return Err(AcfError::EmptyField(field));
    }
    Ok(text.clone())
}

fn parse_required_u64(object: &VdfObject, field: &'static str) -> Result<u64, AcfError> {
    let Some(value) = object.get_ci(field) else {
        return Err(AcfError::MissingField(field));
    };
    let VdfValue::Str(text) = value else {
        return Err(AcfError::InvalidNumber(field));
    };
    text.trim()
        .parse::<u64>()
        .map_err(|_| AcfError::InvalidNumber(field))
}

fn parse_optional_u64(object: &VdfObject, field: &'static str) -> Result<u64, AcfError> {
    match object.get_ci(field) {
        None => Ok(0),
        Some(VdfValue::Str(text)) if text.trim().is_empty() => Ok(0),
        Some(VdfValue::Str(text)) => text
            .trim()
            .parse::<u64>()
            .map_err(|_| AcfError::InvalidNumber(field)),
        Some(VdfValue::Object(_)) => Err(AcfError::InvalidNumber(field)),
    }
}

fn parse_optional_u32(object: &VdfObject, field: &'static str) -> Result<u32, AcfError> {
    match object.get_ci(field) {
        None => Ok(0),
        Some(VdfValue::Str(text)) if text.trim().is_empty() => Ok(0),
        Some(VdfValue::Str(text)) => text
            .trim()
            .parse::<u32>()
            .map_err(|_| AcfError::InvalidNumber(field)),
        Some(VdfValue::Object(_)) => Err(AcfError::InvalidNumber(field)),
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    column: usize,
}

impl Parser {
    fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect(),
            pos: 0,
            line: 1,
            column: 1,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }

    fn error(&self, message: impl Into<String>) -> VdfError {
        VdfError::new(self.line, self.column, message)
    }

    fn error_at(&self, line: usize, column: usize, message: impl Into<String>) -> VdfError {
        VdfError::new(line, column, message)
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while self.peek().is_some_and(char::is_whitespace) {
                self.bump();
            }
            if self.peek() == Some('/') && self.peek_next() == Some('/') {
                while let Some(ch) = self.bump() {
                    if ch == '\n' {
                        break;
                    }
                }
                continue;
            }
            break;
        }
    }

    fn parse_root(&mut self) -> Result<VdfObject, VdfError> {
        let mut root = VdfObject::default();
        loop {
            self.skip_ws_and_comments();
            match self.peek() {
                None => break,
                Some('}') => return Err(self.error("unexpected '}' at top level")),
                Some(_) => {
                    let entry = self.parse_entry()?;
                    root.entries.push(entry);
                }
            }
        }
        Ok(root)
    }

    fn parse_object(&mut self) -> Result<VdfObject, VdfError> {
        let mut object = VdfObject::default();
        loop {
            self.skip_ws_and_comments();
            match self.peek() {
                None => return Err(self.error("unterminated object; expected '}'")),
                Some('}') => {
                    self.bump();
                    break;
                }
                Some(_) => {
                    let entry = self.parse_entry()?;
                    object.entries.push(entry);
                }
            }
        }
        Ok(object)
    }

    fn parse_entry(&mut self) -> Result<(String, VdfValue), VdfError> {
        self.skip_ws_and_comments();
        let key = self.parse_key()?;
        self.skip_ws_and_comments();
        let value = match self.peek() {
            None => return Err(self.error("unexpected end of input; expected a value")),
            Some('{') => {
                self.bump();
                VdfValue::Object(self.parse_object()?)
            }
            Some('}') => return Err(self.error("unexpected '}' while expecting a value")),
            Some(_) => VdfValue::Str(self.parse_value_token()?),
        };
        Ok((key, value))
    }

    fn parse_key(&mut self) -> Result<String, VdfError> {
        match self.peek() {
            None => Err(self.error("unexpected end of input; expected a key")),
            Some('"') => self.parse_quoted(),
            Some('{') | Some('}') => Err(self.error("unexpected brace; expected a key")),
            Some(_) => self.parse_bare(),
        }
    }

    fn parse_value_token(&mut self) -> Result<String, VdfError> {
        match self.peek() {
            None => Err(self.error("unexpected end of input; expected a value")),
            Some('"') => self.parse_quoted(),
            Some('{') | Some('}') => Err(self.error("unexpected brace; expected a value")),
            Some(_) => self.parse_bare(),
        }
    }

    fn parse_bare(&mut self) -> Result<String, VdfError> {
        let mut token = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() || matches!(ch, '{' | '}' | '"') {
                break;
            }
            if ch == '/' && self.peek_next() == Some('/') {
                break;
            }
            token.push(ch);
            self.bump();
        }
        if token.is_empty() {
            return Err(self.error("expected a token"));
        }
        Ok(token)
    }

    fn parse_quoted(&mut self) -> Result<String, VdfError> {
        let start_line = self.line;
        let start_column = self.column;
        self.bump();
        let mut value = String::new();
        loop {
            match self.bump() {
                None => {
                    return Err(self.error_at(
                        start_line,
                        start_column,
                        "unterminated quoted string",
                    ));
                }
                Some('"') => return Ok(value),
                Some('\\') => match self.bump() {
                    None => {
                        return Err(self.error_at(
                            start_line,
                            start_column,
                            "unterminated escape sequence in quoted string",
                        ));
                    }
                    Some('\\') => value.push('\\'),
                    Some('"') => value.push('"'),
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    Some(other) => {
                        value.push('\\');
                        value.push(other);
                    }
                },
                Some(ch) => value.push(ch),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modern_library_folders_with_escaped_windows_paths() {
        let text = r#"
        // Steam library folders
        "libraryfolders"
        {
            "0"
            {
                "path"      "C:\\Program Files (x86)\\Steam"
                "label"     ""
                "apps"
                {
                    "440"   "123456"
                    "620"   "7890"
                }
            }
            "1"
            {
                "path"      "D:\\SteamLibrary"
                "totalsize" "0"
            }
        }
        "#;
        let paths = parse_library_folders(text).unwrap();
        assert_eq!(
            paths,
            vec![
                r"C:\Program Files (x86)\Steam".to_string(),
                r"D:\SteamLibrary".to_string()
            ]
        );
    }

    #[test]
    fn parses_legacy_library_folders_and_dedupes() {
        let text = r#"
        "LibraryFolders"
        {
            "TimeNextStatsReport"  "1670000000"
            "ContentStatsID"       "-123456789"
            "1"                    "C:\\SteamLibrary"
            "2"                    "D:\\Games\\SteamLibrary"
            "3"                    "D:\\Games\\SteamLibrary"
            "4"                    "D:/Games/SteamLibrary"
            "5"                    "D:\\Games\\SteamLibrary\\"
        }
        "#;
        let paths = parse_library_folders(text).unwrap();
        assert_eq!(
            paths,
            vec![
                r"C:\SteamLibrary".to_string(),
                r"D:\Games\SteamLibrary".to_string()
            ]
        );
    }

    #[test]
    fn handles_escaped_quotes_and_backslashes() {
        let root = parse_vdf(r#""Root" { "quote" "Say \"hi\" \\ done" }"#).unwrap();
        let inner = root.get_object_ci("root").unwrap();
        assert_eq!(inner.get_str_ci("QUOTE"), Some(r#"Say "hi" \ done"#));
    }

    #[test]
    fn lookup_is_case_insensitive_and_skips_comments() {
        let text = r#"
        // leading comment
        "ROOT"
        {
            "MiXeD" "Value" // trailing comment
        }
        "#;
        let root = parse_vdf(text).unwrap();
        let object = root.get_object_ci("root").unwrap();
        assert_eq!(object.get_str_ci("mixed"), Some("Value"));
    }

    #[test]
    fn parses_app_manifest_fields() {
        let text = r#"
        "AppState"
        {
            "appid"        "1245620"
            "name"         "ELDEN RING"
            "installdir"   "ELDEN RING"
            "SizeOnDisk"   "75161927680"
            "LastPlayed"   "1710000000"
            "StateFlags"   "4"
        }
        "#;
        let manifest = parse_app_manifest(text).unwrap();
        assert_eq!(
            manifest,
            AppManifest {
                appid: 1_245_620,
                name: "ELDEN RING".into(),
                installdir: "ELDEN RING".into(),
                size_on_disk: 75_161_927_680,
                last_played: 1_710_000_000,
                state_flags: 4,
            }
        );
    }

    #[test]
    fn app_manifest_defaults_optional_fields_and_handles_escaped_name() {
        let text = r#"
        "appstate"
        {
            "AppID" "620"
            "Name" "Portal \"2\""
        }
        "#;
        let manifest = parse_app_manifest(text).unwrap();
        assert_eq!(manifest.appid, 620);
        assert_eq!(manifest.name, r#"Portal "2""#);
        assert_eq!(manifest.installdir, "");
        assert_eq!(manifest.size_on_disk, 0);
        assert_eq!(manifest.last_played, 0);
        assert_eq!(manifest.state_flags, 0);
    }

    #[test]
    fn rejects_malformed_vdf_without_panicking() {
        for input in [
            "\"key\"",
            "\"key\" { \"inner\" \"value\"",
            "\"unterminated",
            "\"key\" \"value\" }",
            "}",
            "{ \"key\" \"value\" }",
            "\"key\" \"value\\",
        ] {
            assert!(
                parse_vdf(input).is_err(),
                "expected parse error for {input:?}"
            );
        }
    }

    #[test]
    fn empty_input_parses_to_empty_object() {
        assert_eq!(parse_vdf(""), Ok(VdfObject::default()));
        assert_eq!(parse_library_folders(""), Ok(Vec::new()));
    }

    #[test]
    fn parses_localconfig_playtime_entries() {
        let text = r#"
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
                            "1245620"
                            {
                                "LastPlayed" "1710000000"
                                "Playtime"   "2556"
                            }
                            "620" { "playtime" "45" }
                            "not-an-app" { "Playtime" "10" }
                            "440" { "Playtime" "oops" }
                            "999" { "LastPlayed" "1" }
                        }
                    }
                }
            }
        }
        "#;
        let playtimes = parse_playtime_vdf(text).unwrap();
        assert_eq!(playtimes.get(&1_245_620), Some(&2_556));
        assert_eq!(playtimes.get(&620), Some(&45));
        assert!(!playtimes.contains_key(&440));
        assert!(!playtimes.contains_key(&999));

        assert!(
            parse_playtime_vdf(r#""Other" { "Playtime" "10" }"#)
                .unwrap()
                .is_empty()
        );
        assert!(parse_playtime_vdf(r#""UserLocalConfigStore" { "#).is_err());
    }

    #[test]
    fn rejects_malformed_app_manifests() {
        assert_eq!(
            parse_app_manifest(r#""AppState" { "appid" "not-a-number" "name" "X" }"#),
            Err(AcfError::InvalidNumber("appid"))
        );
        assert_eq!(
            parse_app_manifest(r#""Other" { "appid" "1" }"#),
            Err(AcfError::MissingAppState)
        );
        assert_eq!(
            parse_app_manifest(r#""AppState" { "appid" "1" }"#),
            Err(AcfError::MissingField("name"))
        );
        assert_eq!(
            parse_app_manifest(r#""AppState" { "appid" "1" "name" "  " }"#),
            Err(AcfError::EmptyField("name"))
        );
        assert_eq!(
            parse_app_manifest(r#""AppState" { "appid" "1" "name" "X" "StateFlags" "abc" }"#),
            Err(AcfError::InvalidNumber("StateFlags"))
        );
        assert!(parse_app_manifest("\"AppState\" { \"appid\" ").is_err());
    }
}
