//! Configuration storage.
//!
//! The YAML layout is compatible with Tabby's `config.yaml`: core settings live
//! under `appearance`, `terminal`, `hotkeys`, `profiles`, ..., while settings
//! belonging to unknown (plugin) providers are preserved verbatim.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping as YamlMap, Value as Yaml};

use super::schemes::TerminalColorScheme;

pub const CONFIG_VERSION: u32 = 2;
const LEGACY_SCROLLBACK_DEFAULT: usize = 25_000;
const SCROLLBACK_DEFAULT: usize = 10_000;

// ---------------------------------------------------------------------------
// Platform defaults

const CORE_DEFAULTS: &str = include_str!("../../assets/config/core.yaml");
const PLUGIN_DEFAULTS: &str = include_str!("../../assets/config/plugins.yaml");
#[cfg(windows)]
const PLATFORM_DEFAULTS: &str = include_str!("../../assets/config/windows.yaml");
#[cfg(target_os = "macos")]
const PLATFORM_DEFAULTS: &str = include_str!("../../assets/config/macos.yaml");
#[cfg(all(unix, not(target_os = "macos")))]
const PLATFORM_DEFAULTS: &str = include_str!("../../assets/config/linux.yaml");

fn parse_yaml(source: &str, what: &str) -> Yaml {
    serde_yaml::from_str(source).unwrap_or_else(|err| {
        log::error!("Could not parse built-in {what} defaults: {err}");
        Yaml::Mapping(YamlMap::new())
    })
}

/// Deep merge `patch` into `base`.
///
/// Mappings merge recursively; every other value (including arrays) replaces
/// the base value, matching Tabby's configuration semantics.
pub fn merge_yaml(base: &mut Yaml, patch: Yaml) {
    match (base, patch) {
        (Yaml::Mapping(base_map), Yaml::Mapping(patch_map)) => {
            for (key, value) in patch_map {
                if let Some(existing) = base_map.get_mut(&key) {
                    merge_yaml(existing, value);
                } else {
                    base_map.insert(key, value);
                }
            }
        }
        (base, patch) => *base = patch,
    }
}

/// Remove Tabby's merge metadata before writing the config back out.
pub fn strip_non_structural(value: &mut Yaml) {
    match value {
        Yaml::Mapping(map) => {
            map.retain(|key, _| key.as_str().map_or(true, |k| !k.starts_with("__")));
            for (_, value) in map.iter_mut() {
                strip_non_structural(value);
            }
        }
        Yaml::Sequence(seq) => {
            for value in seq {
                strip_non_structural(value);
            }
        }
        _ => {}
    }
}

/// The full built-in configuration for this platform.
pub fn defaults_value() -> Yaml {
    let mut value = parse_yaml(CORE_DEFAULTS, "core");
    merge_yaml(&mut value, parse_yaml(PLATFORM_DEFAULTS, "platform"));
    merge_yaml(&mut value, parse_yaml(PLUGIN_DEFAULTS, "plugin"));

    // Make sure the typed defaults are present even when the YAML above drifts.
    let typed = match serde_yaml::to_value(Config::defaults_only()) {
        Ok(typed) => typed,
        Err(err) => {
            log::error!("Could not serialize built-in typed defaults: {err}");
            Yaml::Null
        }
    };
    if !typed.is_null() {
        merge_yaml(&mut value, typed);
    }
    strip_non_structural(&mut value);
    value
}

pub fn default_config_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("TABIR_CONFIG_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.is_empty() {
                return PathBuf::from(appdata).join("tabir");
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            return home.join("Library").join("Application Support").join("tabir");
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(config) = dirs::config_dir() {
            return config.join("tabir");
        }
    }
    PathBuf::from(".tabir")
}

pub fn executable_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// Detect portable mode: a `data` directory beside the executable.
pub fn portable_dir() -> Option<PathBuf> {
    let exe = executable_dir()?;
    let data = exe.join("data");
    if data.is_dir() {
        Some(data)
    } else if exe.join("portable.txt").is_file() {
        Some(exe)
    } else {
        None
    }
}

pub fn resolve_config_path(explicit: Option<&Path>, portable: bool) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_path_buf();
    }
    if portable {
        if let Some(dir) = portable_dir() {
            return dir.join("config.yaml");
        }
        if let Some(dir) = executable_dir() {
            return dir.join("data").join("config.yaml");
        }
    }
    default_config_dir().join("config.yaml")
}

// ---------------------------------------------------------------------------
// Typed configuration

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Appearance {
    pub animations: bool,
    pub dock: String,
    pub dock_screen: String,
    pub dock_fill: f32,
    pub dock_space: f32,
    pub dock_hide_on_blur: bool,
    pub dock_always_on_top: bool,
    pub flex_tabs: bool,
    pub tabs_location: String,
    pub tabs_in_fullscreen: bool,
    pub cycle_tabs: bool,
    pub theme: String,
    pub frame: String,
    pub css: String,
    pub opacity: f32,
    pub vibrancy: bool,
    pub vibrancy_type: String,
    pub last_tab_closes_window: bool,
    pub spaciness: f32,
    pub color_scheme_mode: String,
    #[serde(flatten)]
    pub extra: YamlMap,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            animations: true,
            dock: "off".into(),
            dock_screen: "current".into(),
            dock_fill: 0.5,
            dock_space: 1.0,
            dock_hide_on_blur: false,
            dock_always_on_top: true,
            flex_tabs: false,
            tabs_location: "top".into(),
            tabs_in_fullscreen: false,
            cycle_tabs: true,
            theme: "Follow the color scheme".into(),
            frame: "thin".into(),
            css: String::new(),
            opacity: 1.0,
            vibrancy: false,
            vibrancy_type: "blur".into(),
            last_tab_closes_window: false,
            spaciness: 1.0,
            color_scheme_mode: "dark".into(),
            extra: YamlMap::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchOptions {
    pub regex: bool,
    pub whole_word: bool,
    pub case_sensitive: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self { regex: false, whole_word: false, case_sensitive: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Terminal {
    pub frontend: String,
    pub font: String,
    #[serde(rename = "fontSize")]
    pub font_size: f32,
    pub font_weight: u32,
    pub font_weight_bold: u32,
    pub fallback_font: Option<String>,
    pub line_padding: f32,
    pub bell: String,
    pub bell_flash_frame: bool,
    pub desktop_notifications: bool,
    pub bracketed_paste: bool,
    pub background: String,
    pub ligatures: bool,
    pub cursor: String,
    pub cursor_blink: bool,
    pub hide_tab_index: bool,
    pub show_tab_profile_icon: bool,
    pub hide_close_button: bool,
    pub hide_tab_options_button: bool,
    pub right_click: String,
    pub right_click_selects_word: bool,
    pub link_modifier: String,
    pub paste_on_middle_click: bool,
    pub copy_on_select: bool,
    pub copy_as_html: bool,
    pub scroll_on_input: bool,
    pub alt_is_meta: bool,
    pub word_separator: String,
    pub color_scheme: TerminalColorScheme,
    pub light_color_scheme: TerminalColorScheme,
    pub custom_color_schemes: Vec<TerminalColorScheme>,
    pub warn_on_multiline_paste: bool,
    pub search_regex_always_enabled: bool,
    pub search_options: SearchOptions,
    pub detect_progress: bool,
    pub scrollback_lines: usize,
    pub draw_bold_text_in_bright_colors: bool,
    pub sixel: bool,
    pub minimum_contrast_ratio: f32,
    pub palette_generate: bool,
    pub palette_harmonious: bool,
    pub replace_newlines_with_spaces_on_paste: bool,
    pub trim_whitespace_on_paste: bool,
    pub auto_open: bool,
    #[serde(rename = "useConPTY")]
    pub use_conpty: bool,
    pub environment: BTreeMap<String, String>,
    pub set_com_spec: bool,
    pub windows_refresh_environment: bool,
    pub profile: Option<String>,
    pub show_builtin_profiles: bool,
    pub show_recent_profiles: usize,
    pub pane_resize_step: f32,
    pub focus_follows_mouse: bool,
    pub identification: Option<String>,
    #[serde(flatten)]
    pub extra: YamlMap,
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            frontend: "xterm-webgl".into(),
            font: default_font_family().into(),
            font_size: 14.0,
            font_weight: 400,
            font_weight_bold: 700,
            fallback_font: None,
            line_padding: 0.0,
            bell: "off".into(),
            bell_flash_frame: false,
            desktop_notifications: true,
            bracketed_paste: true,
            background: "theme".into(),
            ligatures: false,
            cursor: "block".into(),
            cursor_blink: true,
            hide_tab_index: false,
            show_tab_profile_icon: false,
            hide_close_button: false,
            hide_tab_options_button: false,
            right_click: default_right_click().into(),
            right_click_selects_word: false,
            link_modifier: "none".into(),
            paste_on_middle_click: default_middle_click(),
            copy_on_select: cfg!(windows),
            copy_as_html: true,
            scroll_on_input: true,
            alt_is_meta: false,
            word_separator: " ()[]{}\"'".into(),
            color_scheme: TerminalColorScheme::tabir_default(),
            light_color_scheme: TerminalColorScheme::tabir_default_light(),
            custom_color_schemes: Vec::new(),
            warn_on_multiline_paste: true,
            search_regex_always_enabled: false,
            search_options: SearchOptions::default(),
            detect_progress: true,
            scrollback_lines: SCROLLBACK_DEFAULT,
            draw_bold_text_in_bright_colors: true,
            sixel: true,
            minimum_contrast_ratio: 4.0,
            palette_generate: false,
            palette_harmonious: false,
            replace_newlines_with_spaces_on_paste: false,
            trim_whitespace_on_paste: true,
            auto_open: true,
            use_conpty: true,
            environment: BTreeMap::new(),
            set_com_spec: false,
            windows_refresh_environment: true,
            profile: Some("local:default".into()),
            show_builtin_profiles: true,
            show_recent_profiles: 3,
            pane_resize_step: 0.1,
            focus_follows_mouse: false,
            identification: cfg!(windows).then(|| "wt".to_string()),
            extra: YamlMap::new(),
        }
    }
}

fn default_font_family() -> &'static str {
    "JetBrains Mono Nerd Font"
}

fn default_right_click() -> &'static str {
    if cfg!(windows) {
        "clipboard"
    } else {
        "menu"
    }
}

fn default_middle_click() -> bool {
    !cfg!(windows)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HotkeyValue {
    One(String),
    Many(Vec<String>),
    /// Plugin markers such as `hotkeys.profile` are mappings, not bindings.
    Other(Yaml),
}

impl Default for HotkeyValue {
    fn default() -> Self {
        HotkeyValue::Many(Vec::new())
    }
}

impl HotkeyValue {
    pub fn strokes(&self) -> Vec<String> {
        match self {
            HotkeyValue::One(s) => {
                if s.is_empty() {
                    Vec::new()
                } else {
                    vec![s.clone()]
                }
            }
            HotkeyValue::Many(v) => v.clone(),
            HotkeyValue::Other(_) => Vec::new(),
        }
    }

    pub fn from_strokes(strokes: Vec<String>) -> Self {
        HotkeyValue::Many(strokes)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Hotkeys {
    #[serde(flatten)]
    pub bindings: BTreeMap<String, HotkeyValue>,
}

impl Hotkeys {
    pub fn get(&self, id: &str) -> Vec<String> {
        self.bindings.get(id).map(HotkeyValue::strokes).unwrap_or_default()
    }

    pub fn set(&mut self, id: impl Into<String>, strokes: Vec<String>) {
        self.bindings.insert(id.into(), HotkeyValue::from_strokes(strokes));
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RecentProfile {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    pub options: Yaml,
}

impl Default for RecentProfile {
    fn default() -> Self {
        Self { id: String::new(), kind: String::new(), name: String::new(), options: Yaml::Null }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default)]
    pub terminal: Terminal,
    #[serde(default)]
    pub hotkeys: Hotkeys,
    #[serde(default)]
    pub profiles: Vec<super::profiles::Profile>,
    #[serde(default)]
    pub groups: Vec<super::profiles::ProfileGroup>,
    #[serde(default)]
    pub profile_defaults: BTreeMap<String, Yaml>,
    #[serde(default)]
    pub recover_tabs: bool,
    #[serde(default)]
    pub enable_analytics: bool,
    #[serde(default)]
    pub enable_welcome_tab: bool,
    #[serde(default)]
    pub enable_automatic_updates: bool,
    #[serde(default)]
    pub hide_tray: bool,
    #[serde(default)]
    pub electron_flags: Vec<String>,
    #[serde(default)]
    pub vault: Option<Yaml>,
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default)]
    pub enable_experimental_features: bool,
    #[serde(default)]
    pub plugin_blacklist: Vec<String>,
    #[serde(default)]
    pub command_blacklist: Vec<String>,
    #[serde(default)]
    pub provider_blacklist: Vec<String>,
    #[serde(default)]
    pub profile_blacklist: Vec<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub default_quick_connect_provider: String,
    #[serde(default)]
    pub show_profile_tree: bool,
    #[serde(default)]
    pub recent_profiles: Vec<RecentProfile>,
    #[serde(flatten)]
    pub extra: YamlMap,
}

impl Default for Config {
    fn default() -> Self {
        Self::from_yaml(Yaml::Null).unwrap_or_else(|_| Self::defaults_only())
    }
}

impl Config {
    /// Typed defaults only; used as the final layer of the built-in defaults.
    pub fn defaults_only() -> Self {
        Self {
            version: CONFIG_VERSION,
            appearance: Appearance::default(),
            terminal: Terminal::default(),
            hotkeys: Hotkeys::default(),
            profiles: Vec::new(),
            groups: Vec::new(),
            profile_defaults: BTreeMap::new(),
            recover_tabs: true,
            enable_analytics: true,
            enable_welcome_tab: true,
            enable_automatic_updates: true,
            hide_tray: false,
            electron_flags: Vec::new(),
            vault: None,
            encrypted: false,
            enable_experimental_features: false,
            plugin_blacklist: Vec::new(),
            command_blacklist: Vec::new(),
            provider_blacklist: Vec::new(),
            profile_blacklist: Vec::new(),
            language: None,
            default_quick_connect_provider: "ssh".into(),
            show_profile_tree: false,
            recent_profiles: Vec::new(),
            extra: YamlMap::new(),
        }
    }

    pub fn from_yaml(user: Yaml) -> Result<Self, serde_yaml::Error> {
        let mut value = defaults_value();
        if !user.is_null() {
            merge_yaml(&mut value, user);
        }
        strip_non_structural(&mut value);
        serde_yaml::from_value(value)
    }

    /// Apply one-time schema migrations. Returns whether anything changed.
    ///
    /// Version 2 lowers the default scrollback from 25,000 to 10,000. Only a
    /// config that still has the old default is changed; other values are
    /// preserved. After this migration, version 2 configs may keep 25,000 if
    /// the user selects it again.
    pub fn apply_migrations(&mut self, previous_version: u32) -> bool {
        let mut changed = false;
        if previous_version < 2 && self.terminal.scrollback_lines == LEGACY_SCROLLBACK_DEFAULT {
            self.terminal.scrollback_lines = SCROLLBACK_DEFAULT;
            changed = true;
        }
        if changed {
            self.version = CONFIG_VERSION;
        }
        changed
    }

    pub fn to_yaml(&self) -> Yaml {
        let mut value = serde_yaml::to_value(self).unwrap_or(Yaml::Null);
        strip_non_structural(&mut value);
        value
    }

    pub fn color_scheme(&self) -> &TerminalColorScheme {
        if self.appearance.color_scheme_mode == "light" {
            &self.terminal.light_color_scheme
        } else {
            &self.terminal.color_scheme
        }
    }

    pub fn profile_defaults_for(&self, kind: &str) -> Yaml {
        self.profile_defaults.get(kind).cloned().unwrap_or(Yaml::Null)
    }
}

// ---------------------------------------------------------------------------
// Store

#[derive(Debug)]
pub struct ConfigStore {
    pub path: PathBuf,
    pub config: Config,
    pub load_error: Option<String>,
    pub dirty: bool,
}

impl ConfigStore {
    pub fn load(path: PathBuf) -> Self {
        let mut store = Self {
            path,
            config: Config::default(),
            load_error: None,
            dirty: false,
        };

        if !store.path.exists() {
            return store;
        }

        match fs::read_to_string(&store.path) {
            Ok(source) => match serde_yaml::from_str::<Yaml>(&source) {
                Ok(user) => {
                    let previous_version = match &user {
                        Yaml::Mapping(map) => map
                            .get(Yaml::String("version".into()))
                            .and_then(Yaml::as_u64)
                            .unwrap_or(0) as u32,
                        _ => 0,
                    };
                    match Config::from_yaml(user) {
                        Ok(mut config) => {
                            if config.apply_migrations(previous_version) {
                                log::info!(
                                    "Migrated scrollback default from {} to {}",
                                    LEGACY_SCROLLBACK_DEFAULT,
                                    SCROLLBACK_DEFAULT
                                );
                                store.dirty = true;
                            }
                            store.config = config;
                        }
                        Err(err) => {
                            store.load_error = Some(format!(
                                "Could not parse {}: {err}. Using defaults; the original file was kept.",
                                store.path.display()
                            ));
                            log::error!("{}", store.load_error.as_deref().unwrap_or(""));
                        }
                    }
                }
                Err(err) => {
                    store.load_error = Some(format!(
                        "Could not parse {}: {err}. Using defaults; the original file was kept.",
                        store.path.display()
                    ));
                    log::error!("{}", store.load_error.as_deref().unwrap_or(""));
                }
            },
            Err(err) => {
                store.load_error = Some(format!("Could not read {}: {err}", store.path.display()));
                log::error!("{}", store.load_error.as_deref().unwrap_or(""));
            }
        }

        store
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        self.config.version = CONFIG_VERSION;
        let yaml = serde_yaml::to_string(&self.config.to_yaml())
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let header = "# TabiR configuration. TabiR uses the Tabby-compatible YAML schema.\n";
        let tmp = self.path.with_extension("yaml.tmp");
        fs::write(&tmp, format!("{header}{yaml}"))?;
        #[cfg(windows)]
        {
            // std::fs::rename does not replace an existing file on Windows.
            if self.path.exists() {
                fs::remove_file(&self.path)?;
            }
        }
        match fs::rename(&tmp, &self.path) {
            Ok(()) => {
                self.dirty = false;
                Ok(())
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                Err(err)
            }
        }
    }

    pub fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        match self.save() {
            Ok(()) => log::debug!("Configuration saved to {}", self.path.display()),
            Err(err) => log::error!("Could not save configuration: {err}"),
        }
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrays_replace_and_mappings_merge() {
        let mut base: Yaml = serde_yaml::from_str("a: [1, 2]\nb: {c: 1, d: 2}\ne: 1").unwrap();
        let patch: Yaml = serde_yaml::from_str("a: [3]\nb: {c: 9}\nf: 3").unwrap();
        merge_yaml(&mut base, patch);
        let value: serde_json::Value = serde_json::to_value(&base).unwrap();
        assert_eq!(value["a"], serde_json::json!([3]));
        assert_eq!(value["b"]["c"], 9);
        assert_eq!(value["b"]["d"], 2);
        assert_eq!(value["e"], 1);
        assert_eq!(value["f"], 3);
    }

    #[test]
    fn defaults_include_core_and_plugin_settings() {
        let config = Config::from_yaml(Yaml::Null).unwrap();
        assert_eq!(config.terminal.font_size, 14.0);
        assert_eq!(config.terminal.scrollback_lines, 10000);
        assert!(config.recover_tabs);
        assert!(config.hotkeys.get("close-tab").iter().any(|x| x == "Ctrl-Shift-W"));
        assert!(!config.hotkeys.get("paste").is_empty());
    }

    #[test]
    fn unknown_keys_round_trip() {
        let user: Yaml = serde_yaml::from_str(
            "profiles: []\nsomePlugin:\n  nested: [1, 2]\nterminal:\n  fontSize: 20\n",
        )
        .unwrap();
        let mut config = Config::from_yaml(user).unwrap();
        assert_eq!(config.terminal.font_size, 20.0);
        config.extra.insert(
            Yaml::from("runtimeOnly"),
            Yaml::from("kept"),
        );
        let yaml = config.to_yaml();
        assert_eq!(yaml["somePlugin"]["nested"][1], Yaml::from(2));
        assert_eq!(yaml["runtimeOnly"], Yaml::from("kept"));
    }

    #[test]
    fn strips_non_structural_keys() {
        let mut value: Yaml = serde_yaml::from_str("a: {__nonStructural: true, b: 1}").unwrap();
        strip_non_structural(&mut value);
        let text = serde_yaml::to_string(&value).unwrap();
        assert!(!text.contains("nonStructural"));
        assert!(text.contains("b: 1"));
    }

    #[test]
    fn migrates_legacy_scrollback_default_on_load() {
        let dir = std::env::temp_dir().join(format!("tabir-migration-v1-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.yaml");
        fs::write(&path, "version: 1\nterminal:\n  scrollbackLines: 25000\n").unwrap();

        let store = ConfigStore::load(path);
        assert_eq!(store.config.terminal.scrollback_lines, SCROLLBACK_DEFAULT);
        assert_eq!(store.config.version, CONFIG_VERSION);
        assert!(store.dirty);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn preserves_scrollback_after_migration_version() {
        let dir = std::env::temp_dir().join(format!("tabir-migration-v2-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.yaml");
        fs::write(&path, "version: 2\nterminal:\n  scrollbackLines: 25000\n").unwrap();

        let store = ConfigStore::load(path);
        assert_eq!(store.config.terminal.scrollback_lines, 25_000);
        assert!(!store.dirty);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_and_reload() {
        let dir = std::env::temp_dir().join(format!("tabir-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.yaml");
        let mut store = ConfigStore::load(path.clone());
        store.config.terminal.font_size = 19.0;
        store.mark_dirty();
        store.save().unwrap();
        let reloaded = ConfigStore::load(path);
        assert_eq!(reloaded.config.terminal.font_size, 19.0);
        let _ = fs::remove_dir_all(&dir);
    }
}
