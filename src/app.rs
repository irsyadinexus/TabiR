//! Application state, window layout and actions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{
    Align2, Color32, CornerRadius, Frame, Id, Key, Margin, Order, Pos2, Rect,
    RichText, Sense, Stroke, TextEdit, Ui, Vec2, ViewportCommand,
};
use serde::{Deserialize, Serialize};

use crate::core::config::{Config, ConfigStore};
use crate::core::hotkeys::{HotkeyRegistry, KNOWN_ACTIONS};
use crate::core::i18n;
use crate::core::profiles::{LocalOptions, Profile, ProfilesService, TypedOptions};
use crate::core::schemes;
use crate::core::util::expand_tilde;
use crate::platform::{self, GlobalHotkey};
use crate::plugins::PluginHost;
use crate::terminal::input::{self, encode_key};
use crate::terminal::osc::Occasion;
use crate::ui::profile_editor::{self, EditorOutcome, ProfileEditor};
use crate::ui::settings::{self, SettingsActions, SettingsPage, SettingsState};
use crate::ui::tab_bar::{self, TabBarAction, TabBarState};
use crate::ui::tabs::{
    clone_layout, local_profile_with_cwd, Pane, PaneEvent, PaneLayout, SplitAxis, Tab,
};
use crate::ui::terminal_view::{self, PaneUiContext, TerminalUiAction};
use crate::ui::theme::{self, UiTheme, WideFonts};

// ---------------------------------------------------------------------------
// Command line

fn locale_wide_fonts(locale: &str) -> WideFonts {
    if matches!(
        locale.split(['-', '_']).next().unwrap_or_default(),
        "zh" | "ja" | "ko"
    ) {
        WideFonts::Cjk
    } else {
        WideFonts::None
    }
}

fn config_wide_fonts(config: &Config) -> WideFonts {
    let mut fonts = WideFonts::None;
    for name in config
        .profiles
        .iter()
        .map(|profile| profile.name.as_str())
        .chain(config.groups.iter().map(|group| group.name.as_str()))
    {
        for c in name.chars() {
            fonts = fonts.union(theme::wide_fonts_for(c));
            if fonts == WideFonts::All {
                return fonts;
            }
        }
    }
    fonts
}

#[derive(Clone, Debug, Default)]
pub struct CliOptions {
    pub config: Option<PathBuf>,
    pub portable: bool,
    pub profile: Option<String>,
    pub command: Option<String>,
    pub open: Option<String>,
    pub hidden: bool,
    pub debug: bool,
    pub new_window: bool,
    pub no_recovery: bool,
    pub help: bool,
    pub version: bool,
}

impl CliOptions {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut options = CliOptions::default();
        let mut args = args.into_iter().peekable();
        while let Some(arg) = args.next() {
            let (flag, inline) = match arg.split_once('=') {
                Some((flag, value)) if flag.starts_with('-') => (flag.to_string(), Some(value.to_string())),
                _ => (arg.clone(), None),
            };
            let mut value = |name: &str| -> Result<String, String> {
                if let Some(value) = inline.clone() {
                    return Ok(value);
                }
                args.next()
                    .ok_or_else(|| format!("Missing value for {name}"))
            };
            match flag.as_str() {
                "-h" | "--help" => options.help = true,
                "-v" | "--version" => options.version = true,
                "--portable" => options.portable = true,
                "--hidden" => options.hidden = true,
                "--debug" => options.debug = true,
                "--new-window" => options.new_window = true,
                "--no-recovery" => options.no_recovery = true,
                "--config" => options.config = Some(PathBuf::from(value("--config")?)),
                "-p" | "--profile" => options.profile = Some(value("--profile")?),
                "-c" | "--command" => options.command = Some(value("--command")?),
                "--open" => options.open = Some(value("--open")?),
                "--" => {
                    if let Some(next) = args.next() {
                        options.open = Some(next);
                    }
                }
                other if other.starts_with('-') => {
                    return Err(format!("Unknown option: {other}"));
                }
                other => {
                    options.open = Some(other.to_string());
                }
            }
        }
        Ok(options)
    }

    pub fn help_text() -> &'static str {
        "TabiR - terminal emulator\n\n\
Usage: tabir [options] [path|url]\n\n\
Options:\n\
  -p, --profile <id|name>   Open a profile\n\
  -c, --command <id|name>   Open a profile (compatibility)\n\
      --open <path|url>     Open a directory, file or URL\n\
      --config <path>       Use an alternate config file\n\
      --portable            Use portable configuration beside the executable\n\
      --hidden              Start hidden (requires a global hotkey)\n\
      --no-recovery         Do not restore the previous session\n\
      --new-window          Start a separate window\n\
      --debug               Enable debug logging\n\
  -h, --help                Show this help\n\
  -v, --version             Show the version\n"
    }
}

// ---------------------------------------------------------------------------
// Supporting UI state

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectorMode {
    OpenTab,
    ReplaceTab,
    SplitPane(SplitAxis),
    Serial,
}

struct ProfileSelector {
    mode: SelectorMode,
    filter: String,
    quick: String,
    provider: String,
    focus: bool,
}

enum SelectorOutcome {
    Select(Profile),
    Edit(Profile),
    Delete(String),
    New(String),
    ManageProfiles,
    Close,
}

struct CommandPalette {
    query: String,
    selected: usize,
    focus: bool,
    opened: Instant,
}

#[derive(Clone)]
struct ContextMenuState {
    tab_id: u64,
    pane_id: u64,
    pos: Pos2,
    opened: Instant,
    row: usize,
    column: usize,
}

#[derive(Debug, Clone)]
enum ContextAction {
    Copy,
    Paste,
    SelectAll,
    Search,
    Clear,
    Split(SplitAxis),
    ClosePane,
    Maximize,
    Reset,
    OpenLink(String),
    CopyPath,
    Settings,
}

#[derive(Clone)]
struct TabContextMenu {
    tab_id: u64,
    pos: Pos2,
    opened: Instant,
}

#[derive(Debug, Clone)]
enum TabContextAction {
    Rename,
    Duplicate,
    Pin,
    MoveLeft,
    MoveRight,
    Close,
    CloseOthers,
    Restart,
    Explode,
    Combine,
}

struct RenameState {
    tab_id: u64,
    value: String,
    focus: bool,
}

enum ConfirmAction {
    CloseTab(u64),
    Paste { tab_id: u64, pane_id: u64, text: String },
    Quit,
}

struct ConfirmState {
    title: String,
    message: String,
    label: String,
    action: ConfirmAction,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

struct Toast {
    id: u64,
    title: String,
    body: String,
    kind: ToastKind,
    created: Instant,
    osc_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct RecoveryState {
    columns: u16,
    rows: u16,
    #[serde(default)]
    last_cwd: Option<PathBuf>,
    tabs: Vec<RecoveredTab>,
}

#[derive(Serialize, Deserialize)]
struct RecoveredTab {
    title: Option<String>,
    color: Option<String>,
    active_pane: u64,
    layout: PaneLayout,
    panes: Vec<RecoveredPane>,
}

#[derive(Serialize, Deserialize)]
struct RecoveredPane {
    id: u64,
    #[serde(default)]
    cwd: Option<PathBuf>,
    profile: Profile,
}

struct ClosedTab {
    title: Option<String>,
    color: Option<Color32>,
    active_pane: u64,
    layout: PaneLayout,
    profiles: Vec<(u64, Profile)>,
}

// ---------------------------------------------------------------------------
// Application

pub struct TabirApp {
    config: ConfigStore,
    config_dir: PathBuf,
    theme: UiTheme,
    tabs: Vec<Tab>,
    active_tab: usize,
    previous_tab: Option<usize>,
    next_tab_id: u64,
    next_pane_id: u64,
    hotkeys: HotkeyRegistry,
    profiles: ProfilesService,
    settings: SettingsState,
    editor: Option<ProfileEditor>,
    selector: Option<ProfileSelector>,
    palette: Option<CommandPalette>,
    context_menu: Option<ContextMenuState>,
    tab_context: Option<TabContextMenu>,
    rename: Option<RenameState>,
    confirm: Option<ConfirmState>,
    pending_paste: Option<(u64, u64, String)>,
    toasts: Vec<Toast>,
    next_toast_id: u64,
    clipboard: Option<arboard::Clipboard>,
    zoom: f32,
    terminal_focused: bool,
    focused_pane: Option<(u64, u64)>,
    window_focused: bool,
    terminal_size: (u16, u16),
    pane_rects: HashMap<u64, Rect>,
    tab_bar: TabBarState,
    closed_tabs: Vec<ClosedTab>,
    broadcast_all_tabs: bool,
    fullscreen: bool,
    window_visible: bool,
    request_quit: bool,
    active_selector_mode: SelectorMode,
    hidden_applied: bool,
    show_welcome: bool,
    welcome_focus: bool,
    needs_theme: bool,
    needs_terminal_config: bool,
    needs_hotkeys: bool,
    needs_palette: bool,
    needs_fonts: bool,
    wide_fonts: WideFonts,
    config_changed_at: Option<Instant>,
    last_save: Instant,
    recovery_dirty: bool,
    recovery_at: Option<Instant>,
    global_hotkey: Option<GlobalHotkey>,
    global_spec: Option<String>,
    plugin_host: PluginHost,
    cli: CliOptions,
    last_window_title: String,
    frame_count: u64,
    started: Instant,
    screenshot_path: Option<PathBuf>,
    screenshot_requested: bool,
    screenshot_delay: Duration,
}

impl TabirApp {
    pub fn new(cc: &eframe::CreationContext<'_>, cli: CliOptions, config_path: PathBuf) -> Self {
        log::info!("loading configuration from {}", config_path.display());
        let mut config = ConfigStore::load(config_path.clone());
        if cli.portable {
            config.path = config_path;
        }
        let config_dir = config
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let _ = std::fs::create_dir_all(&config_dir);
        let language = crate::core::i18n::detect_locale(config.config.language.as_deref());
        crate::core::i18n::set_locale(&language);
        let wide_fonts = locale_wide_fonts(&language).union(config_wide_fonts(&config.config));
        theme::install_fonts(&cc.egui_ctx, &config.config.terminal.font, wide_fonts);
        let theme = theme::theme_for(&config.config);
        theme::apply(&cc.egui_ctx, &config.config, 1.0);
        log::info!("discovering profiles and serial ports");
        let profiles = ProfilesService::new(&config.config);
        let plugin_host = PluginHost::new(&config_dir, &config.config);
        let settings = SettingsState::new(config_dir.clone(), env!("CARGO_PKG_VERSION"));
        let clipboard = arboard::Clipboard::new().ok();
        log::info!("constructing application state");
        let mut app = Self {
            config,
            config_dir,
            theme,
            tabs: Vec::new(),
            active_tab: 0,
            previous_tab: None,
            next_tab_id: 1,
            next_pane_id: 1,
            hotkeys: HotkeyRegistry::default(),
            profiles,
            settings,
            editor: None,
            selector: None,
            palette: None,
            context_menu: None,
            tab_context: None,
            rename: None,
            confirm: None,
            pending_paste: None,
            toasts: Vec::new(),
            next_toast_id: 1,
            clipboard,
            zoom: 1.0,
            terminal_focused: true,
            focused_pane: None,
            window_focused: true,
            terminal_size: (100, 30),
            pane_rects: HashMap::new(),
            tab_bar: TabBarState::default(),
            closed_tabs: Vec::new(),
            broadcast_all_tabs: false,
            fullscreen: false,
            window_visible: true,
            request_quit: false,
            active_selector_mode: SelectorMode::OpenTab,
            hidden_applied: false,
            show_welcome: false,
            welcome_focus: false,
            needs_theme: false,
            needs_terminal_config: false,
            needs_hotkeys: true,
            needs_palette: false,
            needs_fonts: false,
            wide_fonts,
            config_changed_at: None,
            last_save: Instant::now(),
            recovery_dirty: false,
            recovery_at: None,
            global_hotkey: None,
            global_spec: None,
            plugin_host,
            cli,
            last_window_title: String::new(),
            frame_count: 0,
            started: Instant::now(),
            screenshot_path: std::env::var_os("TABIR_SCREENSHOT").map(PathBuf::from),
            screenshot_requested: false,
            screenshot_delay: std::env::var("TABIR_SCREENSHOT_DELAY_MS")
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .map(Duration::from_millis)
                .unwrap_or(Duration::from_millis(1500)),
        };
        app.hotkeys = HotkeyRegistry::from_config(&app.config.config.hotkeys);
        app.settings.plugin_list = app.plugin_host.plugin_views();
        if let Some(error) = app.config.load_error.clone() {
            app.toast(ToastKind::Error, "Configuration error", error);
        }
        app.refresh_global_hotkey(&cc.egui_ctx);
        log::info!("application initialized");
        app
    }

    fn startup(&mut self, ctx: &egui::Context) {
        let fallback_cwd = self.recovery_last_cwd();
        if let Some(open) = self.cli.open.clone() {
            self.startup_open(&open);
        } else if let Some(profile) = self.cli.profile.clone().or_else(|| self.cli.command.clone()) {
            match self.resolve_profile(&profile) {
                Some(profile) => self.launch_profile(profile, SelectorMode::OpenTab, ctx),
                None => self.toast(
                    ToastKind::Error,
                    "Profile not found",
                    format!("No profile named {profile:?}"),
                ),
            }
        } else if self.config.config.recover_tabs
            && !self.cli.no_recovery
            && self.restore_recovery()
        {
            // restored
        } else {
            self.open_default_tab_at(fallback_cwd.as_deref());
        }

        if self.tabs.is_empty() {
            self.open_default_tab_at(fallback_cwd.as_deref());
        }
        if self.config.config.enable_welcome_tab && !self.cli.hidden {
            self.show_welcome = true;
            self.welcome_focus = true;
        }
        if self.cli.hidden {
            log::info!("Startup requested hidden; a registered global toggle-window hotkey is required to show the window.");
        }
    }

    fn open_default_tab_at(&mut self, cwd: Option<&Path>) {
        if let Some(profile) = self.default_profile() {
            self.open_tab_with_profile(profile, cwd);
        } else {
            self.toast(
                ToastKind::Error,
                "No profiles",
                "No shell or profile is available.",
            );
        }
    }

    fn recovery_last_cwd(&self) -> Option<PathBuf> {
        let source = std::fs::read_to_string(self.recovery_path()).ok()?;
        serde_json::from_str::<RecoveryState>(&source)
            .ok()
            .and_then(|state| state.last_cwd)
    }

    fn startup_open(&mut self, value: &str) {
        if value.starts_with("http://") || value.starts_with("https://") {
            if let Err(error) = webbrowser::open(value) {
                self.toast(ToastKind::Error, "Could not open URL", error.to_string());
            }
            return;
        }
        if let Ok(url) = url::Url::parse(value) {
            match url.scheme() {
                "ssh" => {
                    let user = if url.username().is_empty() {
                        String::new()
                    } else {
                        format!("{}@", url.username())
                    };
                    let host = url.host_str().unwrap_or_default();
                    let port = url.port().unwrap_or(22);
                    let query = format!("{user}{host}:{port}");
                    if let Some(profile) =
                        ProfilesService::quick_connect(&self.config.config, "ssh", &query)
                    {
                        self.open_tab_with_profile(profile, None);
                        return;
                    }
                }
                "telnet" => {
                    let host = url.host_str().unwrap_or_default();
                    let port = url.port().unwrap_or(23);
                    if let Some(profile) = ProfilesService::quick_connect(
                        &self.config.config,
                        "telnet",
                        &format!("{host}:{port}"),
                    ) {
                        self.open_tab_with_profile(profile, None);
                        return;
                    }
                }
                "serial" => {
                    let path = url.path().trim_start_matches('/');
                    if let Some(profile) = ProfilesService::quick_connect(
                        &self.config.config,
                        "serial",
                        path,
                    ) {
                        self.open_tab_with_profile(profile, None);
                        return;
                    }
                }
                "file" => {
                    if let Ok(path) = url.to_file_path() {
                        self.open_path(&path);
                        return;
                    }
                }
                _ => {}
            }
        }
        let path = expand_tilde(value);
        let path = PathBuf::from(path);
        if path.exists() {
            self.open_path(&path);
        } else {
            self.toast(
                ToastKind::Error,
                "Path not found",
                format!("{} does not exist", path.display()),
            );
        }
    }

    fn open_path(&mut self, path: &Path) {
        let directory = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent().map(Path::to_path_buf).unwrap_or_else(|| path.to_path_buf())
        };
        let base = self
            .profiles
            .builtin
            .iter()
            .find(|profile| profile.kind == "local")
            .cloned()
            .or_else(|| self.default_profile());
        let Some(base) = base else {
            self.toast(ToastKind::Error, "No shell", "Could not determine a local shell");
            return;
        };
        let mut profile = local_profile_with_cwd(&base, &self.config.config, Some(&directory));
        profile.name = directory
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| format!("{name} ({})", base.name))
            .unwrap_or_else(|| base.name.clone());
        profile.color = base.color.clone();
        self.open_tab_with_profile(profile, Some(&directory));
    }

    fn default_profile(&self) -> Option<Profile> {
        if let Some(id) = &self.config.config.terminal.profile {
            if let Some(profile) = self.profile_by_id(id) {
                return Some(profile);
            }
        }
        self.profile_by_id("local:default")
            .or_else(|| self.profiles.builtin.iter().find(|p| p.kind == "local").cloned())
            .or_else(|| {
                self.profiles
                    .all(&self.config.config)
                    .into_iter()
                    .find(|profile| !profile.is_template)
            })
    }

    fn profile_by_id(&self, id: &str) -> Option<Profile> {
        self.config
            .config
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .cloned()
            .or_else(|| {
                self.profiles
                    .builtin
                    .iter()
                    .find(|profile| profile.id == id)
                    .cloned()
            })
            .or_else(|| {
                for group in &self.config.config.groups {
                    if let Some(found) = find_group_profile(group, id) {
                        return Some(found);
                    }
                }
                None
            })
    }

    fn resolve_profile(&self, query: &str) -> Option<Profile> {
        self.profiles
            .find(&self.config.config, query)
            .or_else(|| self.profile_by_id(query))
            .or_else(|| {
                self.profiles
                    .all(&self.config.config)
                    .into_iter()
                    .find(|profile| profile.name.eq_ignore_ascii_case(query))
            })
    }

    fn open_tab_with_profile(
        &mut self,
        profile: Profile,
        inherited_cwd: Option<&Path>,
    ) -> usize {
        let (columns, rows) = self.terminal_size;
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        let pane_id = self.next_pane_id;
        self.next_pane_id += 1;
        let tab = Tab::new(
            tab_id,
            pane_id,
            profile.clone(),
            &self.config.config,
            columns,
            rows,
            inherited_cwd,
        );
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.terminal_focused = true;
        self.profiles.launch(&mut self.config.config, &profile);
        self.mark_config_dirty();
        self.mark_recovery_dirty();
        tab_id as usize
    }

    fn launch_profile(&mut self, profile: Profile, mode: SelectorMode, ctx: &egui::Context) {
        if profile.is_template {
            self.open_profile_editor(profile, None);
            return;
        }
        match mode {
            SelectorMode::OpenTab | SelectorMode::Serial => {
                self.open_tab_with_profile(profile, None);
            }
            SelectorMode::ReplaceTab => {
                if !self.tabs.is_empty() {
                    let old = self.tabs.remove(self.active_tab);
                    self.save_closed_tab(old);
                }
                let index = self.active_tab.min(self.tabs.len());
                let old_len = self.tabs.len();
                self.open_tab_with_profile(profile, None);
                if let Some(tab) = self.tabs.pop() {
                    self.tabs.insert(index.min(old_len), tab);
                    self.active_tab = index.min(old_len);
                }
            }
            SelectorMode::SplitPane(axis) => {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    let pane_id = tab.active_pane;
                    self.split_pane(tab.id, pane_id, axis, false);
                }
            }
        }
        let _ = ctx;
    }

    fn split_pane(&mut self, tab_id: u64, pane_id: u64, axis: SplitAxis, new_first: bool) {
        let Some(index) = self.tab_index_by_id(tab_id) else {
            return;
        };
        let config = &self.config.config;
        let (profile, cwd) = match self.tabs[index].pane(pane_id) {
            Some(pane) => {
                let mut profile = pane.profile.clone();
                profile.id = format!("{}:split:{}", profile.kind, crate::core::util::random_id());
                profile.is_builtin = false;
                let cwd = if profile.kind == "local" {
                    pane.current_cwd()
                } else {
                    None
                };
                (profile, cwd)
            }
            None => return,
        };
        let new_id = self.next_pane_id;
        self.next_pane_id += 1;
        let split_id = self.next_pane_id;
        self.next_pane_id += 1;
        let tab = &mut self.tabs[index];
        let Some(id) = tab.split(
            pane_id,
            axis,
            new_first,
            new_id,
            profile,
            config,
            cwd.as_deref(),
        ) else {
            return;
        };
        tab.active_pane = id;
        tab.maximized = None;
        self.active_tab = index;
        self.terminal_focused = true;
        self.set_terminal_focus(Some((tab_id, id)));
        self.mark_recovery_dirty();
        let _ = split_id;
    }

    // -----------------------------------------------------------------------
    // Main loop

    fn poll_sessions(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        for tab in &mut self.tabs {
            for (pane_id, event) in tab.poll() {
                events.push((tab.id, pane_id, event));
            }
        }
        for (tab_id, pane_id, event) in events {
            self.handle_pane_event(ctx, tab_id, pane_id, event);
        }
    }

    fn handle_pane_event(
        &mut self,
        ctx: &egui::Context,
        tab_id: u64,
        pane_id: u64,
        event: PaneEvent,
    ) {
        let active = self.tabs.get(self.active_tab).map(|tab| tab.id) == Some(tab_id);
        let tab_title = self
            .tab_index_by_id(tab_id)
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.title(&self.config.config))
            .unwrap_or_else(|| "TabiR".into());
        match event {
            PaneEvent::TitleChanged { initial } => {
                if !active && !initial {
                    self.mark_tab_activity(tab_id);
                }
                self.mark_recovery_dirty();
            }
            PaneEvent::Progress => {
                if !active {
                    self.mark_tab_activity(tab_id);
                }
                self.mark_recovery_dirty();
            }
            PaneEvent::CwdChanged => {
                self.mark_recovery_dirty();
            }
            PaneEvent::Bell => {
                if !active {
                    self.mark_tab_activity(tab_id);
                }
                match self.config.config.terminal.bell.as_str() {
                    "audio" => platform::ring_bell(),
                    "visual" => {}
                    _ => {}
                }
                if self.config.config.terminal.bell_flash_frame && !ctx.input(|i| i.focused) {
                    ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                        egui::UserAttentionType::Informational,
                    ));
                }
            }
            PaneEvent::ClipboardStore(text) => {
                self.copy_text(ctx, &text);
            }
            PaneEvent::Notification(notification) => {
                let should_show = match notification.occasion {
                    Occasion::Unfocused => !ctx.input(|i| i.focused),
                    Occasion::Invisible => !self.window_visible,
                };
                if should_show {
                    let title = notification
                        .title
                        .clone()
                        .unwrap_or_else(|| tab_title.clone());
                    self.toast_with_osc(
                        ToastKind::Info,
                        &title,
                        &notification.body,
                        notification.id.clone(),
                    );
                    if self.config.config.terminal.desktop_notifications {
                        platform::notify(&title, &notification.body);
                    }
                    if !active {
                        self.mark_tab_activity(tab_id);
                    }
                }
            }
            PaneEvent::CloseNotification(id) => {
                self.toasts.retain(|toast| toast.osc_id.as_deref() != Some(id.as_str()));
            }
            PaneEvent::LinkHover(_) => {}
            PaneEvent::WideFonts(fonts) => self.request_wide_fonts(fonts),
            PaneEvent::Closed(_) => {
                self.mark_tab_activity(tab_id);
                if let Some(index) = self.tab_index_by_id(tab_id) {
                    let behavior = self.tabs[index]
                        .pane(pane_id)
                        .map(|pane| {
                            pane.profile
                                .behavior_on_session_end
                                .clone()
                                .unwrap_or_else(|| "auto".into())
                        })
                        .unwrap_or_else(|| "auto".into());
                    if behavior == "close" {
                        self.request_close_tab(tab_id, false, ctx);
                    } else {
                        self.toast(
                            ToastKind::Warning,
                            "Session ended",
                            format!("{tab_title} exited."),
                        );
                    }
                }
            }
        }
    }

    fn request_wide_fonts(&mut self, fonts: WideFonts) {
        let merged = self.wide_fonts.union(fonts);
        if merged != self.wide_fonts {
            self.wide_fonts = merged;
            self.needs_fonts = true;
        }
    }

    fn apply_pending_config(&mut self, ctx: &egui::Context) {
        if self.needs_fonts {
            theme::install_fonts(ctx, &self.config.config.terminal.font, self.wide_fonts);
            self.needs_fonts = false;
        }
        if self.needs_theme {
            self.theme = theme::theme_for(&self.config.config);
            theme::apply(ctx, &self.config.config, 1.0);
            self.needs_theme = false;
        }
        if self.needs_palette || self.needs_terminal_config {
            for tab in &mut self.tabs {
                if self.needs_palette {
                    tab.set_palette(&self.config.config);
                }
                if self.needs_terminal_config {
                    for pane in &mut tab.panes {
                        pane.screen.set_config(&self.config.config);
                    }
                }
            }
            self.needs_palette = false;
            self.needs_terminal_config = false;
            self.mark_recovery_dirty();
        }
        if self.needs_hotkeys {
            self.hotkeys = HotkeyRegistry::from_config(&self.config.config.hotkeys);
            self.needs_hotkeys = false;
            self.refresh_global_hotkey(ctx);
        }
    }

    fn refresh_global_hotkey(&mut self, ctx: &egui::Context) {
        let spec = self
            .config
            .config
            .hotkeys
            .get("toggle-window")
            .into_iter()
            .next()
            .filter(|value| !value.trim().is_empty());
        if spec == self.global_spec && self.global_hotkey.is_some() {
            return;
        }
        self.global_hotkey = None;
        self.global_spec = spec.clone();
        if let Some(spec) = spec {
            self.global_hotkey = GlobalHotkey::register(&spec, ctx.clone());
            if self.global_hotkey.is_none() {
                log::warn!("Could not register global hotkey {spec:?}");
            }
        }
    }

    fn process_global_hotkey(&mut self, ctx: &egui::Context) {
        if self
            .global_hotkey
            .as_ref()
            .is_some_and(GlobalHotkey::take_triggered)
        {
            self.toggle_window(ctx);
        }
    }

    fn toggle_window(&mut self, ctx: &egui::Context) {
        if self.window_visible {
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            self.window_visible = false;
        } else {
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            self.window_visible = true;
        }
    }

    fn draw_tab_bar(&mut self, ctx: &egui::Context) {
        if self.fullscreen && !self.config.config.appearance.tabs_in_fullscreen {
            return;
        }
        let placement = self.config.config.appearance.tabs_location.clone();
        let bar_height =
            (52.0 * self.config.config.appearance.spaciness).clamp(38.0, 72.0);
        let frame = Frame::new()
            .fill(self.theme.panel)
            .inner_margin(Margin::symmetric(4, 4));
        let mut actions = Vec::new();
        let response = if placement == "bottom" {
            egui::TopBottomPanel::bottom("tab-bar")
                .exact_height(bar_height)
                .frame(frame)
                .show(ctx, |ui| {
                    actions = tab_bar::show(
                        ui,
                        &mut self.tab_bar,
                        &self.tabs,
                        self.active_tab,
                        &self.config.config,
                        &self.theme,
                        ctx.input(|i| i.time),
                    );
                })
        } else {
            egui::TopBottomPanel::top("tab-bar")
                .exact_height(bar_height)
                .frame(frame)
                .show(ctx, |ui| {
                    actions = tab_bar::show(
                        ui,
                        &mut self.tab_bar,
                        &self.tabs,
                        self.active_tab,
                        &self.config.config,
                        &self.theme,
                        ctx.input(|i| i.time),
                    );
                })
        };
        let _ = response;
        for action in actions {
            match action {
                TabBarAction::Select(index) => self.set_active_tab(index),
                TabBarAction::Close(index) => {
                    if let Some(tab) = self.tabs.get(index) {
                        let id = tab.id;
                        self.request_close_tab(id, false, ctx);
                    }
                }
                TabBarAction::New => {
                    if let Some(profile) = self.default_profile() {
                        self.launch_profile(profile, SelectorMode::OpenTab, ctx);
                    }
                }
                TabBarAction::NewProfile => {
                    self.selector = Some(ProfileSelector {
                        mode: SelectorMode::OpenTab,
                        filter: String::new(),
                        quick: String::new(),
                        provider: self.config.config.default_quick_connect_provider.clone(),
                        focus: true,
                    });
                    self.active_selector_mode = SelectorMode::OpenTab;
                }
                TabBarAction::Rename(index) => {
                    if let Some(tab) = self.tabs.get(index) {
                        self.rename = Some(RenameState {
                            tab_id: tab.id,
                            value: tab.title(&self.config.config),
                            focus: true,
                        });
                    }
                }
                TabBarAction::Context(index, pos) => {
                    if let Some(tab) = self.tabs.get(index) {
                        self.tab_context = Some(TabContextMenu {
                            tab_id: tab.id,
                            pos,
                            opened: Instant::now(),
                        });
                    }
                }
                TabBarAction::Settings => {
                    self.open_settings();
                }
                TabBarAction::CommandPalette => {
                    self.palette = Some(CommandPalette {
                        query: String::new(),
                        selected: 0,
                        focus: true,
                        opened: Instant::now(),
                    });
                }
                TabBarAction::Reorder(from, to) => self.move_tab(from, to),
            }
        }
    }

    fn draw_central(&mut self, ctx: &egui::Context) {
        // New tabs and panes should start at the size they will actually occupy.
        // Spawning them at a placeholder size makes full-screen TUIs (which
        // layout around their initial grid) resize and misplace their cursor.
        self.terminal_size = terminal_grid_size(
            ctx,
            &self.config.config,
            ctx.available_rect(),
            self.zoom,
        );
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(self.theme.background)
                    .inner_margin(Margin::same(0)),
            )
            .show(ctx, |ui| {
                if self.tabs.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(ui.available_height() * 0.35);
                            ui.label(RichText::new("TabiR").size(34.0).color(self.theme.accent));
                            ui.label(RichText::new("No open tabs").color(self.theme.muted));
                            if ui.button("New tab").clicked() {
                                if let Some(profile) = self.default_profile() {
                                    self.launch_profile(profile, SelectorMode::OpenTab, ctx);
                                }
                            }
                        });
                    });
                    return;
                }
                let index = self.active_tab.min(self.tabs.len() - 1);
                let mut tab = self.tabs.remove(index);
                let base = PaneUiContext {
                    config: &self.config.config,
                    theme: &self.theme,
                    font: theme::term_font(&self.config.config, self.zoom),
                    focused: self.terminal_focused && !self.modal_open(),
                    now: ui.input(|i| i.time),
                    show_toolbar: true,
                    multi_pane: tab.layout.pane_count() > 1,
                    tab_color: tab.color,
                };
                self.pane_rects.clear();
                let rect = ui.max_rect();
                let mut actions = Vec::new();
                draw_layout(
                    ui,
                    rect,
                    &mut tab.layout,
                    &mut tab.panes,
                    tab.active_pane,
                    tab.maximized,
                    &mut self.pane_rects,
                    &base,
                    &mut actions,
                );
                let tab_id = tab.id;
                self.tabs.insert(index, tab);
                self.active_tab = index;
                self.process_terminal_actions(ctx, tab_id, actions);
            });
    }

    fn process_terminal_actions(
        &mut self,
        ctx: &egui::Context,
        tab_id: u64,
        actions: Vec<(u64, TerminalUiAction)>,
    ) {
        for (pane_id, action) in actions {
            let tab_index = self
                .tab_index_by_id(tab_id)
                .or_else(|| self.tab_index_by_pane(pane_id));
            match action {
                TerminalUiAction::Focus => {
                    if let Some(index) = tab_index {
                        if let Some(tab) = self.tabs.get_mut(index) {
                            tab.active_pane = pane_id;
                            tab.has_activity = false;
                            tab.ever_active = true;
                        }
                        self.active_tab = index;
                        self.terminal_focused = true;
                        self.set_terminal_focus(Some((tab_id, pane_id)));
                        self.mark_recovery_dirty();
                    }
                }
                TerminalUiAction::Copy(text) => self.copy_text(ctx, &text),
                TerminalUiAction::Paste => self.paste_into_pane(ctx, tab_id, pane_id),
                TerminalUiAction::OpenLink(link) => {
                    if let Err(error) = webbrowser::open(&link) {
                        self.toast(
                            ToastKind::Error,
                            "Could not open link",
                            format!("{link}: {error}"),
                        );
                    }
                }
                TerminalUiAction::ContextMenu(pos, row, column) => {
                    self.context_menu = Some(ContextMenuState {
                        tab_id,
                        pane_id,
                        pos,
                        opened: Instant::now(),
                        row,
                        column,
                    });
                }
                TerminalUiAction::SearchChanged | TerminalUiAction::Scroll => {
                    ctx.request_repaint();
                }
                TerminalUiAction::Clear => {
                    if let Some(tab) = self.tab_mut_by_id(tab_id) {
                        if let Some(pane) = tab.pane_mut(pane_id) {
                            pane.screen.clear_buffer();
                        }
                    }
                }
                TerminalUiAction::Split(axis) => {
                    self.split_pane(tab_id, pane_id, axis, false);
                }
                TerminalUiAction::ClosePane => {
                    self.close_pane(tab_id, pane_id, ctx);
                }
                TerminalUiAction::Maximize => {
                    if let Some(tab) = self.tab_mut_by_id(tab_id) {
                        tab.maximized = if tab.maximized == Some(pane_id) {
                            None
                        } else {
                            Some(pane_id)
                        };
                    }
                }
                TerminalUiAction::NeedsWideFonts(fonts) => self.request_wide_fonts(fonts),
                TerminalUiAction::ToggleSearch => {
                    ctx.request_repaint();
                }
            }
        }
    }

    fn draw_overlays(&mut self, ctx: &egui::Context) {
        let settings_actions = settings::show(
            ctx,
            &mut self.settings,
            &mut self.config,
            &mut self.profiles,
            &self.theme,
        );
        self.handle_settings_actions(ctx, settings_actions);

        if let Some(editor) = self.editor.as_mut() {
            let outcome = profile_editor::show(ctx, editor, &mut self.config.config, &self.theme);
            if outcome.closed || outcome.saved.is_some() || outcome.deleted.is_some() {
                let editor = self.editor.take();
                self.handle_editor_outcome(outcome, editor);
            }
        }

        let selector_outcome = self.draw_profile_selector(ctx);
        if let Some(outcome) = selector_outcome {
            self.handle_selector_outcome(ctx, outcome);
        }

        if let Some(action) = self.draw_command_palette(ctx) {
            self.handle_hotkey_action(ctx, &action);
        }

        let context_action = self.draw_context_menu(ctx);
        if let Some(action) = context_action {
            self.handle_context_action(ctx, action);
        }
        let tab_action = self.draw_tab_context_menu(ctx);
        if let Some(action) = tab_action {
            self.handle_tab_context_action(ctx, action);
        }

        self.draw_rename(ctx);
        self.draw_confirm(ctx);
        self.draw_welcome(ctx);
        self.draw_toasts(ctx);
    }

    fn handle_settings_actions(&mut self, ctx: &egui::Context, actions: SettingsActions) {
        if actions.changed {
            self.mark_config_dirty();
        }
        if actions.language_changed {
            let language = i18n::detect_locale(self.config.config.language.as_deref());
            i18n::set_locale(&language);
            self.request_wide_fonts(locale_wide_fonts(&language));
        }
        if actions.theme_changed {
            self.needs_theme = true;
            self.needs_palette = true;
        }
        if actions.terminal_changed {
            self.needs_terminal_config = true;
            self.needs_palette = true;
            self.needs_fonts = true;
        }
        if actions.hotkeys_changed {
            self.needs_hotkeys = true;
        }
        if let Some(profile) = actions.edit_profile {
            let original = self
                .config
                .config
                .profiles
                .iter()
                .any(|item| item.id == profile.id)
                .then(|| profile.id.clone());
            self.open_profile_editor(profile, original);
        }
        if let Some(kind) = actions.new_profile {
            self.open_new_profile(&kind);
        }
        if let Some(id) = actions.delete_profile {
            profile_editor::remove_profile(&mut self.config.config, &id);
            self.profiles.rebuild_builtins(&self.config.config);
            self.mark_config_dirty();
            self.toast(ToastKind::Success, "Profile deleted", id);
        }
        if let Some(profile) = actions.open_profile {
            self.launch_profile(profile, SelectorMode::OpenTab, ctx);
        }
        if actions.reload_plugins {
            self.plugin_host.reload(&self.config.config);
            self.settings.plugin_list = self.plugin_host.plugin_views();
        }
        if let Some(path) = actions.open_folder {
            platform::open_path(&path);
        }
    }

    fn open_profile_editor(&mut self, mut profile: Profile, original_id: Option<String>) {
        if profile.is_builtin {
            profile.id = format!("{}:custom:{}", profile.kind, crate::core::util::random_id());
            profile.is_builtin = false;
            profile.is_template = false;
            self.editor = Some(ProfileEditor::new(profile, &self.config.config, None));
        } else {
            self.editor = Some(ProfileEditor::new(
                profile,
                &self.config.config,
                original_id,
            ));
        }
    }

    fn open_new_profile(&mut self, kind: &str) {
        self.editor = Some(ProfileEditor::new_for_kind(kind, &self.config.config));
    }

    fn handle_editor_outcome(&mut self, outcome: EditorOutcome, editor: Option<ProfileEditor>) {
        if let Some(id) = outcome.deleted {
            profile_editor::remove_profile(&mut self.config.config, &id);
            self.profiles.rebuild_builtins(&self.config.config);
            self.mark_config_dirty();
            self.toast(ToastKind::Success, "Profile deleted", id);
            return;
        }
        let Some(mut profile) = outcome.saved else {
            return;
        };
        let original = editor
            .as_ref()
            .and_then(|editor| editor.original_id.clone());
        if profile.id.trim().is_empty() {
            profile.id = format!("{}:custom:{}", profile.kind, crate::core::util::random_id());
        }
        let exists = self
            .config
            .config
            .profiles
            .iter()
            .any(|item| item.id == profile.id)
            || self.profiles.builtin.iter().any(|item| item.id == profile.id);
        if let Some(original) = original {
            if let Some(existing) = self
                .config
                .config
                .profiles
                .iter_mut()
                .find(|item| item.id == original)
            {
                *existing = profile;
            } else {
                self.config.config.profiles.push(profile);
            }
        } else if exists {
            profile.id = format!("{}:custom:{}", profile.kind, crate::core::util::random_id());
            self.config.config.profiles.push(profile);
        } else {
            self.config.config.profiles.push(profile);
        }
        self.profiles.rebuild_builtins(&self.config.config);
        self.mark_config_dirty();
        self.toast(ToastKind::Success, "Profile saved", "The profile is ready to use.");
    }

    fn open_settings(&mut self) {
        self.settings.open = true;
        self.settings.plugin_list = self.plugin_host.plugin_views();
    }

    fn draw_profile_selector(&mut self, ctx: &egui::Context) -> Option<SelectorOutcome> {
        let mut selector = self.selector.take()?;
        let mut outcome = None;
        let mut close = false;
        let config = &self.config.config;
        let recent = self.profiles.recent(config);
        let all = self.profiles.all(config);
        let groups = config.groups.clone();
        let mut open = true;
        egui::Window::new(i18n::t("Open profile"))
            .collapsible(false)
            .resizable(true)
            .default_width(620.0)
            .default_height(500.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(i18n::t("Quick connect"));
                    egui::ComboBox::from_id_salt("quick_provider")
                        .selected_text(&selector.provider)
                        .width(90.0)
                        .show_ui(ui, |ui| {
                            for provider in ["ssh", "telnet", "serial"] {
                                if ui
                                    .selectable_label(selector.provider == provider, provider)
                                    .clicked()
                                {
                                    selector.provider = provider.into();
                                }
                            }
                        });
                    let quick = ui.add(
                        TextEdit::singleline(&mut selector.quick)
                            .hint_text(match selector.provider.as_str() {
                                "ssh" => "user@host:22",
                                "telnet" => "host:23",
                                _ => "COM3@115200",
                            })
                            .desired_width(240.0)
                            .id(Id::new("quick-connect")),
                    );
                    let submit = ui.button(i18n::t("Connect")).clicked()
                        || ((quick.has_focus() || quick.lost_focus())
                            && ui.input(|i| i.key_pressed(Key::Enter)));
                    if submit && !selector.quick.trim().is_empty() {
                        if let Some(profile) = ProfilesService::quick_connect(
                            config,
                            &selector.provider,
                            selector.quick.trim(),
                        ) {
                            outcome = Some(SelectorOutcome::Select(profile));
                        }
                    }
                });
                ui.separator();
                let mut filter_has_focus = false;
                ui.horizontal(|ui| {
                    ui.label(i18n::t("Filter"));
                    let filter_response = ui.add(
                        TextEdit::singleline(&mut selector.filter)
                            .hint_text(i18n::t("Name, host or type"))
                            .desired_width(280.0)
                            .id(Id::new("profile-filter")),
                    );
                    if selector.focus {
                        filter_response.request_focus();
                        selector.focus = false;
                    }
                    filter_has_focus = filter_response.has_focus();
                    if ui.button(i18n::t("New profile")).clicked() {
                        outcome = Some(SelectorOutcome::New("local".into()));
                    }
                    if ui.button(i18n::t("Manage profiles")).clicked() {
                        outcome = Some(SelectorOutcome::ManageProfiles);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(i18n::t("Close")).clicked() {
                            close = true;
                        }
                    });
                });
                ui.separator();
                let filter = selector.filter.to_ascii_lowercase();
                let matches = |profile: &Profile| {
                    filter.is_empty()
                        || profile.name.to_ascii_lowercase().contains(&filter)
                        || profile.kind.contains(&filter)
                        || serde_yaml::to_string(&profile.options)
                            .map(|text| text.to_ascii_lowercase().contains(&filter))
                            .unwrap_or(false)
                };
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_height(330.0)
                    .show(ui, |ui| {
                        let mut section = |ui: &mut Ui, title: &str, profiles: Vec<Profile>| {
                            let profiles: Vec<Profile> =
                                profiles.into_iter().filter(|profile| matches(profile)).collect();
                            if profiles.is_empty() {
                                return;
                            }
                            ui.label(RichText::new(title).strong().color(ui.visuals().weak_text_color()));
                            for profile in profiles {
                                let label = profile_label(&profile);
                                let response = ui.selectable_label(false, label);
                                if response.clicked() {
                                    outcome = Some(SelectorOutcome::Select(profile.clone()));
                                }
                                response.context_menu(|ui| {
                                    if ui.button(i18n::t("Open")).clicked() {
                                        outcome = Some(SelectorOutcome::Select(profile.clone()));
                                        ui.close_menu();
                                    }
                                    if ui.button(i18n::t("Edit")).clicked() {
                                        outcome = Some(SelectorOutcome::Edit(profile.clone()));
                                        ui.close_menu();
                                    }
                                    if !profile.is_builtin && ui.button(i18n::t("Delete")).clicked() {
                                        outcome = Some(SelectorOutcome::Delete(profile.id.clone()));
                                        ui.close_menu();
                                    }
                                });
                            }
                            ui.add_space(4.0);
                        };
                        if !recent.is_empty() {
                            section(ui, &i18n::t("Recent"), recent.clone());
                        }
                        let custom: Vec<Profile> = all
                            .iter()
                            .filter(|profile| !profile.is_builtin && !recent.iter().any(|r| r.id == profile.id))
                            .cloned()
                            .collect();
                        section(ui, &i18n::t("Profiles"), custom);
                        let builtin: Vec<Profile> = all
                            .iter()
                            .filter(|profile| profile.is_builtin)
                            .cloned()
                            .collect();
                        section(ui, &i18n::t("Built-in"), builtin);
                        for group in &groups {
                            let group_profiles = group
                                .profiles
                                .iter()
                                .filter(|profile| matches(profile))
                                .cloned()
                                .collect();
                            section(ui, &group.name, group_profiles);
                        }
                    });
                if outcome.is_none()
                    && filter_has_focus
                    && ui.input(|i| i.key_pressed(Key::Enter))
                {
                    let first = all
                        .iter()
                        .chain(recent.iter())
                        .find(|profile| matches(profile))
                        .cloned();
                    if let Some(profile) = first {
                        outcome = Some(SelectorOutcome::Select(profile));
                    }
                }
            });
        if !open || close {
            close = true;
        }
        if outcome.is_some() {
            close = true;
        }
        if !close {
            self.selector = Some(selector);
        }
        outcome
    }

    fn handle_selector_outcome(&mut self, ctx: &egui::Context, outcome: SelectorOutcome) {
        let mode = self.selector_mode();
        match outcome {
            SelectorOutcome::Select(profile) => {
                self.launch_profile(profile, mode, ctx);
            }
            SelectorOutcome::Edit(profile) => {
                let original = self
                    .config
                    .config
                    .profiles
                    .iter()
                    .any(|item| item.id == profile.id)
                    .then(|| profile.id.clone());
                self.open_profile_editor(profile, original);
            }
            SelectorOutcome::Delete(id) => {
                profile_editor::remove_profile(&mut self.config.config, &id);
                self.profiles.rebuild_builtins(&self.config.config);
                self.mark_config_dirty();
            }
            SelectorOutcome::New(kind) => self.open_new_profile(&kind),
            SelectorOutcome::ManageProfiles => {
                self.open_settings();
                self.settings.page = SettingsPage::Profiles;
            }
            SelectorOutcome::Close => {}
        }
    }

    fn selector_mode(&self) -> SelectorMode {
        self.active_selector_mode
    }

    fn draw_command_palette(&mut self, ctx: &egui::Context) -> Option<String> {
        let mut palette = self.palette.take()?;
        let mut chosen = None;
        let mut close = false;
        let mut commands: Vec<(String, String)> = KNOWN_ACTIONS
            .iter()
            .map(|(id, label)| ((*id).to_string(), (*label).to_string()))
            .collect();
        for command in &self.plugin_host.commands {
            commands.push((
                format!("plugin:{}", command.id),
                format!("Plugin: {}", command.description),
            ));
        }
        commands.push(("settings".into(), "Open settings".into()));
        commands.push(("new-window".into(), "Open a new window".into()));
        let filter = palette.query.to_ascii_lowercase();
        commands.retain(|(id, label)| {
            filter.is_empty()
                || label.to_ascii_lowercase().contains(&filter)
                || id.contains(&filter)
        });
        if palette.selected >= commands.len() {
            palette.selected = 0;
        }
        let window_response = egui::Window::new("Command palette")
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                let response = ui.add(
                    TextEdit::singleline(&mut palette.query)
                        .hint_text("Type a command")
                        .desired_width(480.0)
                        .id(Id::new("command-palette-query")),
                );
                if palette.focus {
                    response.request_focus();
                    palette.focus = false;
                }
                if response.changed() {
                    palette.selected = 0;
                }
                if response.has_focus() && !commands.is_empty() {
                    if ui.input(|i| i.key_pressed(Key::ArrowDown)) {
                        palette.selected = (palette.selected + 1) % commands.len();
                    }
                    if ui.input(|i| i.key_pressed(Key::ArrowUp)) {
                        palette.selected = if palette.selected == 0 {
                            commands.len() - 1
                        } else {
                            palette.selected - 1
                        };
                    }
                }
                if (response.has_focus() || response.lost_focus())
                    && ui.input(|i| i.key_pressed(Key::Enter))
                {
                    if let Some((id, _)) = commands.get(palette.selected) {
                        chosen = Some(id.clone());
                    }
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        for (index, (id, label)) in commands.iter().enumerate() {
                            if ui
                                .selectable_label(palette.selected == index, label)
                                .clicked()
                            {
                                chosen = Some(id.clone());
                            }
                        }
                    });
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    close = true;
                }
            });
        if let Some(window_response) = window_response {
            // Ignore the click that opened the palette: it is outside the
            // window and would otherwise close the palette on its first frame.
            if palette.opened.elapsed() > Duration::from_millis(120) {
                if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                    if ctx.input(|i| i.pointer.any_click())
                        && !window_response.response.rect.contains(pos)
                    {
                        close = true;
                    }
                }
            }
        }
        if chosen.is_some() {
            close = true;
        }
        if !close {
            self.palette = Some(palette);
        }
        chosen
    }

    fn draw_context_menu(&mut self, ctx: &egui::Context) -> Option<ContextAction> {
        let menu = self.context_menu.take()?;
        let Some(tab) = self.tab_by_id(menu.tab_id) else {
            return None;
        };
        let Some(pane) = tab.pane(menu.pane_id) else {
            return None;
        };
        let has_selection = pane.screen.has_selection();
        let link = pane.screen.link_at(menu.row, menu.column);
        let pane_id = menu.pane_id;
        let tab_id = menu.tab_id;
        let mut action = None;
        let mut close = false;
        let area = egui::Area::new(Id::new("terminal-context-menu"))
            .order(Order::Foreground)
            .fixed_pos(menu.pos)
            .show(ctx, |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(170.0);
                    if ui.add_enabled(has_selection, egui::Button::new(i18n::t("Copy"))).clicked() {
                        action = Some(ContextAction::Copy);
                        close = true;
                    }
                    if ui.button(i18n::t("Paste")).clicked() {
                        action = Some(ContextAction::Paste);
                        close = true;
                    }
                    if ui.button(i18n::t("Select all")).clicked() {
                        action = Some(ContextAction::SelectAll);
                        close = true;
                    }
                    if ui.button(i18n::t("Search")).clicked() {
                        action = Some(ContextAction::Search);
                        close = true;
                    }
                    ui.separator();
                    if ui.button(i18n::t("Split right")).clicked() {
                        action = Some(ContextAction::Split(SplitAxis::Horizontal));
                        close = true;
                    }
                    if ui.button(i18n::t("Split down")).clicked() {
                        action = Some(ContextAction::Split(SplitAxis::Vertical));
                        close = true;
                    }
                    if ui.button(i18n::t("Maximize pane")).clicked() {
                        action = Some(ContextAction::Maximize);
                        close = true;
                    }
                    if ui.button(i18n::t("Close pane")).clicked() {
                        action = Some(ContextAction::ClosePane);
                        close = true;
                    }
                    ui.separator();
                    if ui.button(i18n::t("Clear")).clicked() {
                        action = Some(ContextAction::Clear);
                        close = true;
                    }
                    if ui.button(i18n::t("Reset terminal")).clicked() {
                        action = Some(ContextAction::Reset);
                        close = true;
                    }
                    if ui.button(i18n::t("Copy current path")).clicked() {
                        action = Some(ContextAction::CopyPath);
                        close = true;
                    }
                    if let Some(link) = link {
                        if ui.button(i18n::t("Open link")).clicked() {
                            action = Some(ContextAction::OpenLink(link));
                            close = true;
                        }
                    }
                    ui.separator();
                    if ui.button(i18n::t("Settings")).clicked() {
                        action = Some(ContextAction::Settings);
                        close = true;
                    }
                });
            });
        let pointer = ctx.input(|i| i.pointer.interact_pos());
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            close = true;
        }
        if let Some(pos) = pointer {
            if ctx.input(|i| i.pointer.any_click())
                && !area.response.rect.contains(pos)
                && menu.opened.elapsed() > Duration::from_millis(120)
            {
                close = true;
            }
        }
        if action.is_some() {
            self.context_menu = Some(menu);
        } else if !close {
            self.context_menu = Some(menu);
        }
        let _ = (pane_id, tab_id);
        action
    }

    fn handle_context_action(&mut self, ctx: &egui::Context, action: ContextAction) {
        let Some(menu) = self.context_menu.clone() else {
            return;
        };
        match action {
            ContextAction::Copy => {
                if let Some(tab) = self.tab_by_id(menu.tab_id) {
                    if let Some(pane) = tab.pane(menu.pane_id) {
                        if let Some(text) = pane.screen.selection_text() {
                            self.copy_text(ctx, &text);
                        }
                    }
                }
            }
            ContextAction::Paste => self.paste_into_pane(ctx, menu.tab_id, menu.pane_id),
            ContextAction::SelectAll => {
                if let Some(tab) = self.tab_mut_by_id(menu.tab_id) {
                    if let Some(pane) = tab.pane_mut(menu.pane_id) {
                        pane.screen.select_all();
                    }
                }
            }
            ContextAction::Search => {
                if let Some(tab) = self.tab_mut_by_id(menu.tab_id) {
                    if let Some(pane) = tab.pane_mut(menu.pane_id) {
                        pane.screen.search.open = true;
                        pane.screen.search.focus_requested = true;
                        pane.screen.search.invalidate();
                    }
                }
            }
            ContextAction::Clear => {
                if let Some(tab) = self.tab_mut_by_id(menu.tab_id) {
                    if let Some(pane) = tab.pane_mut(menu.pane_id) {
                        pane.screen.clear_buffer();
                    }
                }
            }
            ContextAction::Split(axis) => {
                self.split_pane(menu.tab_id, menu.pane_id, axis, false);
            }
            ContextAction::ClosePane => self.close_pane(menu.tab_id, menu.pane_id, ctx),
            ContextAction::Maximize => {
                if let Some(tab) = self.tab_mut_by_id(menu.tab_id) {
                    tab.maximized = if tab.maximized == Some(menu.pane_id) {
                        None
                    } else {
                        Some(menu.pane_id)
                    };
                }
            }
            ContextAction::Reset => {
                let config = self.config.config.clone();
                if let Some(tab) = self.tab_mut_by_id(menu.tab_id) {
                    if let Some(pane) = tab.pane_mut(menu.pane_id) {
                        pane.restart(&config);
                    }
                }
            }
            ContextAction::OpenLink(link) => {
                let _ = webbrowser::open(&link);
            }
            ContextAction::CopyPath => {
                if let Some(tab) = self.tab_by_id(menu.tab_id) {
                    if let Some(pane) = tab.pane(menu.pane_id) {
                        if let Some(cwd) = pane.current_cwd() {
                            self.copy_text(ctx, &cwd.display().to_string());
                        }
                    }
                }
            }
            ContextAction::Settings => self.open_settings(),
        }
        self.context_menu = None;
    }

    fn draw_tab_context_menu(&mut self, ctx: &egui::Context) -> Option<TabContextAction> {
        let menu = self.tab_context.take()?;
        let Some(tab) = self.tab_by_id(menu.tab_id) else {
            return None;
        };
        let tab_index = self.tab_index_by_id(menu.tab_id).unwrap_or(0);
        let tab_count = self.tabs.len();
        let pane_count = tab.panes.len();
        let pinned = tab.pinned;
        let mut action = None;
        let mut close = false;
        let area = egui::Area::new(Id::new("tab-context-menu"))
            .order(Order::Foreground)
            .fixed_pos(menu.pos)
            .show(ctx, |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(170.0);
                    for (label, item) in [
                        ("Rename", TabContextAction::Rename),
                        ("Duplicate", TabContextAction::Duplicate),
                        (if pinned { "Unpin" } else { "Pin" }, TabContextAction::Pin),
                        ("Move left", TabContextAction::MoveLeft),
                        ("Move right", TabContextAction::MoveRight),
                        ("Restart", TabContextAction::Restart),
                        ("Explode panes", TabContextAction::Explode),
                        ("Combine tabs", TabContextAction::Combine),
                        ("Close", TabContextAction::Close),
                        ("Close others", TabContextAction::CloseOthers),
                    ] {
                        let enabled = match item {
                            TabContextAction::MoveLeft => tab_index > 0,
                            TabContextAction::MoveRight => tab_index + 1 < tab_count,
                            TabContextAction::Explode => pane_count > 1,
                            TabContextAction::Combine | TabContextAction::CloseOthers => {
                                tab_count > 1
                            }
                            _ => true,
                        };
                        if ui.add_enabled(enabled, egui::Button::new(i18n::t(label))).clicked() {
                            action = Some(item);
                            close = true;
                        }
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            close = true;
        }
        if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
            if ctx.input(|i| i.pointer.any_click())
                && !area.response.rect.contains(pos)
                && menu.opened.elapsed() > Duration::from_millis(120)
            {
                close = true;
            }
        }
        if action.is_some() {
            self.tab_context = Some(menu);
        } else if !close {
            self.tab_context = Some(menu);
        }
        action
    }

    fn handle_tab_context_action(&mut self, ctx: &egui::Context, action: TabContextAction) {
        let Some(menu) = self.tab_context.clone() else {
            return;
        };
        let Some(index) = self.tab_index_by_id(menu.tab_id) else {
            return;
        };
        match action {
            TabContextAction::Rename => {
                if let Some(tab) = self.tabs.get(index) {
                    self.rename = Some(RenameState {
                        tab_id: tab.id,
                        value: tab.title(&self.config.config),
                        focus: true,
                    });
                }
            }
            TabContextAction::Duplicate => self.duplicate_tab(index),
            TabContextAction::Pin => {
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.pinned = !tab.pinned;
                }
                self.mark_recovery_dirty();
            }
            TabContextAction::MoveLeft => self.move_tab(index, index.saturating_sub(1)),
            TabContextAction::MoveRight => {
                self.move_tab(index, (index + 1).min(self.tabs.len().saturating_sub(1)))
            }
            TabContextAction::Restart => self.restart_tab(index),
            TabContextAction::Explode => self.explode_tab(index),
            TabContextAction::Combine => self.combine_tabs(index),
            TabContextAction::Close => self.request_close_tab(menu.tab_id, false, ctx),
            TabContextAction::CloseOthers => {
                let keep = menu.tab_id;
                let ids: Vec<u64> = self
                    .tabs
                    .iter()
                    .filter(|tab| tab.id != keep)
                    .map(|tab| tab.id)
                    .collect();
                for id in ids {
                    self.remove_tab(id);
                }
            }
        }
        self.tab_context = None;
    }

    fn draw_rename(&mut self, ctx: &egui::Context) {
        let Some(mut rename) = self.rename.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        egui::Window::new("Rename tab")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                let response = ui.add(
                    TextEdit::singleline(&mut rename.value).desired_width(260.0),
                );
                if rename.focus {
                    response.request_focus();
                    rename.focus = false;
                }
                if (response.has_focus() || response.lost_focus())
                    && ui.input(|i| i.key_pressed(Key::Enter))
                {
                    apply = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("Rename").clicked() {
                        apply = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if apply {
            if let Some(index) = self.tab_index_by_id(rename.tab_id) {
                let value = rename.value.trim();
                self.tabs[index].user_title = (!value.is_empty()).then(|| value.to_string());
                self.mark_recovery_dirty();
            }
        } else if !cancel && open {
            self.rename = Some(rename);
        }
    }

    fn draw_confirm(&mut self, ctx: &egui::Context) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        let mut open = true;
        let mut confirmed = false;
        let mut cancelled = false;
        egui::Window::new(&confirm.title)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(&confirm.message);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(&confirm.label).clicked() {
                        confirmed = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancelled = true;
                    }
                });
            });
        if confirmed {
            match confirm.action {
                ConfirmAction::CloseTab(tab_id) => {
                    self.remove_tab(tab_id);
                }
                ConfirmAction::Paste { tab_id, pane_id, text } => {
                    self.paste_now(tab_id, pane_id, &text, ctx);
                }
                ConfirmAction::Quit => {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        } else if !cancelled && open {
            self.confirm = Some(confirm);
        }
    }

    fn draw_welcome(&mut self, ctx: &egui::Context) {
        if !self.show_welcome {
            return;
        }
        let mut open = true;
        let mut close = false;
        let mut action: Option<&str> = None;
        egui::Window::new("Welcome to TabiR")
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new("TabiR").size(36.0).strong().color(self.theme.accent));
                    ui.label("A terminal for a modern, efficient workflow");
                    ui.add_space(8.0);
                });
                ui.separator();
                ui.label(RichText::new("Quick start").strong());
                ui.horizontal_wrapped(|ui| {
                    if ui.button("New tab").clicked() {
                        action = Some("new-tab");
                    }
                    if ui.button("Choose profile").clicked() {
                        action = Some("profile-selector");
                    }
                    if ui.button(i18n::t("Settings")).clicked() {
                        action = Some("settings");
                    }
                });
                ui.add_space(6.0);
                ui.label(RichText::new("Shortcuts").strong());
                let shortcuts = [
                    ("New tab", "Ctrl+Shift+T"),
                    ("Close tab", "Ctrl+Shift+W"),
                    ("Command palette", "Ctrl+Shift+P"),
                    ("Search", "Ctrl+Shift+F"),
                    ("Split right", "Ctrl+Shift+S"),
                    ("Split down", "Ctrl+Shift+D"),
                ];
                egui::Grid::new("welcome_shortcuts")
                    .num_columns(2)
                    .spacing([20.0, 2.0])
                    .show(ui, |ui| {
                        for (label, keys) in shortcuts {
                            ui.label(label);
                            ui.monospace(keys);
                            ui.end_row();
                        }
                    });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.hyperlink_to("Tabby documentation", "https://tabby.sh");
                    ui.hyperlink_to("Upstream project", "https://github.com/Eugeny/tabby");
                });
                ui.separator();
                if ui.button("Start using TabiR").clicked() {
                    close = true;
                }
            });
        if !open || close {
            self.show_welcome = false;
        }
        if let Some(action) = action {
            self.show_welcome = false;
            self.handle_hotkey_action(ctx, action);
        }
    }

    fn draw_toasts(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let mut dismiss = Vec::new();
        egui::Area::new(Id::new("toasts"))
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, [-14.0, -14.0])
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    for toast in self.toasts.iter().rev().take(5) {
                        let age = now.duration_since(toast.created);
                        if age > Duration::from_secs(9) {
                            dismiss.push(toast.id);
                            continue;
                        }
                        let opacity = if age > Duration::from_secs(7) {
                            1.0 - (age.as_secs_f32() - 7.0) / 2.0
                        } else {
                            1.0
                        };
                        ui.scope(|ui| {
                            ui.set_opacity(opacity.clamp(0.2, 1.0));
                            let color = match toast.kind {
                                ToastKind::Info => self.theme.accent,
                                ToastKind::Success => Color32::from_rgb(90, 200, 120),
                                ToastKind::Warning => Color32::from_rgb(230, 175, 60),
                                ToastKind::Error => Color32::from_rgb(225, 90, 90),
                            };
                            Frame::new()
                                .fill(self.theme.panel_light)
                                .stroke(Stroke::new(1.0_f32, self.theme.border))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let (rect, _) = ui.allocate_exact_size(
                                            Vec2::new(4.0, 32.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect_filled(rect, CornerRadius::same(2), color);
                                        ui.vertical(|ui| {
                                            ui.label(RichText::new(&toast.title).strong());
                                            if !toast.body.is_empty() {
                                                ui.label(
                                                    RichText::new(&toast.body)
                                                        .small()
                                                        .color(self.theme.muted),
                                                );
                                            }
                                        });
                                        if ui.small_button("×").clicked() {
                                            dismiss.push(toast.id);
                                        }
                                    });
                                });
                        });
                        ui.add_space(4.0);
                    }
                });
            });
        self.toasts.retain(|toast| !dismiss.contains(&toast.id));
        if ctx.input(|i| i.pointer.any_click()) {
            if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                let screen = ctx.screen_rect();
                if pos.x > screen.right() - 360.0 && pos.y > screen.bottom() - 400.0 {
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Tabs

    fn set_terminal_focus(&mut self, target: Option<(u64, u64)>) {
        if self.focused_pane == target {
            return;
        }
        if let Some((tab_id, pane_id)) = self.focused_pane {
            if let Some(tab) = self.tab_mut_by_id(tab_id) {
                if let Some(pane) = tab.pane_mut(pane_id) {
                    if let Some(bytes) = input::encode_focus(pane.screen.mode(), false) {
                        pane.write(&bytes);
                    }
                }
            }
        }
        self.focused_pane = target;
        if let Some((tab_id, pane_id)) = target {
            if let Some(tab) = self.tab_mut_by_id(tab_id) {
                if let Some(pane) = tab.pane_mut(pane_id) {
                    if let Some(bytes) = input::encode_focus(pane.screen.mode(), true) {
                        pane.write(&bytes);
                    }
                }
            }
        }
    }

    fn mark_tab_activity(&mut self, tab_id: u64) {
        if let Some(index) = self.tab_index_by_id(tab_id) {
            if self.tabs[index].ever_active {
                self.tabs[index].has_activity = true;
            }
        }
    }

    fn set_active_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if index != self.active_tab {
            self.previous_tab = Some(self.active_tab);
        }
        self.active_tab = index;
        self.tabs[index].has_activity = false;
        self.tabs[index].ever_active = true;
        for tab in &mut self.tabs {
            tab.has_activity = false;
        }
        self.terminal_focused = true;
        if let Some(tab) = self.tabs.get(index) {
            self.set_terminal_focus(Some((tab.id, tab.active_pane)));
        }
        self.mark_recovery_dirty();
    }

    fn tab_index_by_id(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    fn tab_index_by_pane(&self, pane_id: u64) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.panes.iter().any(|pane| pane.id == pane_id))
    }

    fn tab_by_id(&self, id: u64) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn tab_mut_by_id(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    fn request_close_tab(&mut self, tab_id: u64, force: bool, ctx: &egui::Context) {
        if !force && self.should_warn_on_close(tab_id) {
            let title = self
                .tab_by_id(tab_id)
                .map(|tab| tab.title(&self.config.config))
                .unwrap_or_else(|| "this tab".into());
            self.confirm = Some(ConfirmState {
                title: "Close tab".into(),
                message: format!("Close {title} and disconnect its session(s)?"),
                label: "Close".into(),
                action: ConfirmAction::CloseTab(tab_id),
            });
            return;
        }
        self.remove_tab(tab_id);
        let _ = ctx;
    }

    fn should_warn_on_close(&self, tab_id: u64) -> bool {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return false;
        };
        if !tab.has_open_sessions() {
            return false;
        }
        if crate::ui::settings::yaml_get_bool(&self.config.config, &["ssh", "warnOnClose"])
            .unwrap_or(false)
        {
            return tab
                .panes
                .iter()
                .any(|pane| pane.profile.kind == "ssh" && pane.is_open());
        }
        tab.panes.iter().any(|pane| {
            if pane.profile.kind != "ssh" {
                return false;
            }
            if let TypedOptions::Ssh(options) = pane.profile.typed_options(&self.config.config) {
                options.warn_on_close.unwrap_or(false)
            } else {
                false
            }
        })
    }

    fn remove_tab(&mut self, tab_id: u64) {
        let Some(index) = self.tab_index_by_id(tab_id) else {
            return;
        };
        let tab = self.tabs.remove(index);
        self.save_closed_tab(tab);
        if self.tabs.is_empty() {
            if self.config.config.appearance.last_tab_closes_window {
                self.request_quit = true;
            }
        } else if index < self.active_tab {
            self.active_tab -= 1;
        } else if index == self.active_tab {
            self.active_tab = index.min(self.tabs.len() - 1);
        }
        if let Some(index) = self.previous_tab {
            if index >= self.tabs.len() {
                self.previous_tab = None;
            }
        }
        self.terminal_focused = true;
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.set_terminal_focus(Some((tab.id, tab.active_pane)));
        } else {
            self.set_terminal_focus(None);
        }
        self.mark_recovery_dirty();
    }

    fn save_closed_tab(&mut self, tab: Tab) {
        if tab.panes.is_empty() {
            return;
        }
        self.closed_tabs.push(ClosedTab {
            title: tab.user_title,
            color: tab.color,
            active_pane: tab.active_pane,
            layout: tab.layout,
            profiles: tab
                .panes
                .into_iter()
                .map(|pane| (pane.id, pane.profile))
                .collect(),
        });
        if self.closed_tabs.len() > 20 {
            self.closed_tabs.remove(0);
        }
    }

    fn reopen_tab(&mut self) {
        let Some(closed) = self.closed_tabs.pop() else {
            self.toast(ToastKind::Info, "Nothing to reopen", "");
            return;
        };
        let (columns, rows) = self.terminal_size;
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        let mut panes = Vec::new();
        let mut mapping = HashMap::new();
        for (old_id, profile) in &closed.profiles {
            let new_id = self.next_pane_id;
            self.next_pane_id += 1;
            mapping.insert(*old_id, new_id);
            panes.push(Pane::new(
                new_id,
                profile.clone(),
                &self.config.config,
                columns,
                rows,
                None,
            ));
        }
        let layout = clone_layout(&closed.layout, &mapping);
        let active = mapping
            .get(&closed.active_pane)
            .copied()
            .unwrap_or_else(|| layout.leaves().first().copied().unwrap_or(1));
        let mut tab = Tab::from_panes(tab_id, panes, layout);
        tab.user_title = closed.title;
        tab.color = closed.color;
        tab.active_pane = active;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.terminal_focused = true;
        self.mark_recovery_dirty();
    }

    fn duplicate_tab(&mut self, index: usize) {
        let Some(source) = self.tabs.get(index) else {
            return;
        };
        let (columns, rows) = self.terminal_size;
        let mut mapping = HashMap::new();
        let mut panes = Vec::new();
        for pane in &source.panes {
            let new_id = self.next_pane_id;
            self.next_pane_id += 1;
            mapping.insert(pane.id, new_id);
            panes.push(Pane::new(
                new_id,
                pane.profile.clone(),
                &self.config.config,
                columns,
                rows,
                pane.current_cwd().as_deref(),
            ));
        }
        let layout = clone_layout(&source.layout, &mapping);
        let active = mapping.get(&source.active_pane).copied().unwrap_or(1);
        let title = source.user_title.clone();
        let color = source.color;
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        let mut tab = Tab::from_panes(tab_id, panes, layout);
        tab.user_title = title;
        tab.color = color;
        tab.active_pane = active;
        self.tabs.insert(index + 1, tab);
        self.active_tab = index + 1;
        self.terminal_focused = true;
        self.mark_recovery_dirty();
    }

    fn restart_tab(&mut self, index: usize) {
        if let Some(tab) = self.tabs.get_mut(index) {
            for pane in &mut tab.panes {
                pane.restart(&self.config.config);
            }
            tab.maximized = None;
        }
        self.mark_recovery_dirty();
    }

    fn explode_tab(&mut self, index: usize) {
        if index >= self.tabs.len() || self.tabs[index].panes.len() < 2 {
            self.toast(ToastKind::Info, "Nothing to explode", "The tab has only one pane.");
            return;
        }
        let mut tab = self.tabs.remove(index);
        let panes: Vec<Pane> = tab.panes.drain(1..).collect();
        let first = tab.panes.pop().unwrap();
        tab.layout = PaneLayout::leaf(first.id);
        tab.active_pane = first.id;
        tab.panes.push(first);
        self.tabs.insert(index, tab);
        let mut insert = index + 1;
        for pane in panes {
            let pane_id = pane.id;
            let tab_id = self.next_tab_id;
            self.next_tab_id += 1;
            let mut new_tab = Tab::from_panes(tab_id, vec![pane], PaneLayout::leaf(pane_id));
            new_tab.color = self.tabs[index].color;
            new_tab.user_title = Some(new_tab.title(&self.config.config));
            self.tabs.insert(insert, new_tab);
            insert += 1;
        }
        self.active_tab = insert - 1;
        self.terminal_focused = true;
        self.mark_recovery_dirty();
    }

    fn combine_tabs(&mut self, index: usize) {
        if self.tabs.len() < 2 {
            self.toast(ToastKind::Info, "Nothing to combine", "");
            return;
        }
        let mut target = self.tabs.remove(index);
        let mut remaining = Vec::new();
        for tab in self.tabs.drain(..) {
            remaining.push(tab);
        }
        for mut tab in remaining {
            let mut target_pane = target.layout.leaves().last().copied().unwrap_or(target.active_pane);
            for pane in tab.panes.drain(..) {
                let id = pane.id;
                let split_id = self.next_pane_id;
                self.next_pane_id += 1;
                target.layout.split(target_pane, id, split_id, SplitAxis::Horizontal, false);
                target.panes.push(pane);
                target.active_pane = id;
                target_pane = id;
            }
            if target.user_title.is_none() {
                target.user_title = tab.user_title;
            }
        }
        self.tabs.push(target);
        self.active_tab = self.tabs.len() - 1;
        self.terminal_focused = true;
        self.mark_recovery_dirty();
    }

    fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        if self.active_tab == from {
            self.active_tab = to;
        } else if from < self.active_tab && to >= self.active_tab {
            self.active_tab -= 1;
        } else if from > self.active_tab && to <= self.active_tab {
            self.active_tab += 1;
        }
        self.mark_recovery_dirty();
    }

    fn close_pane(&mut self, tab_id: u64, pane_id: u64, ctx: &egui::Context) {
        let Some(index) = self.tab_index_by_id(tab_id) else {
            return;
        };
        if !self.tabs[index].close_pane(pane_id) {
            self.request_close_tab(tab_id, false, ctx);
        } else {
            self.mark_recovery_dirty();
        }
    }

    fn refresh_after_profile_change(&mut self) {
        self.profiles.rebuild_builtins(&self.config.config);
        self.mark_config_dirty();
    }

    // -----------------------------------------------------------------------
    // Clipboard

    fn read_clipboard(&mut self) -> Option<String> {
        self.clipboard
            .as_mut()
            .and_then(|clipboard| clipboard.get_text().ok())
    }

    fn copy_text(&mut self, ctx: &egui::Context, text: &str) {
        ctx.copy_text(text.to_string());
        if let Some(clipboard) = self.clipboard.as_mut() {
            if self.config.config.terminal.copy_as_html {
                let escaped = text
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('"', "&quot;");
                let html = format!("<pre>{escaped}</pre>");
                let _ = clipboard.set_html(html, Some(text.to_string()));
            } else {
                let _ = clipboard.set_text(text.to_string());
            }
        }
    }

    fn copy_selection(&mut self, ctx: &egui::Context) -> bool {
        let selection = self
            .active_pane()
            .and_then(|pane| pane.screen.selection_text())
            .filter(|text| !text.is_empty());
        if let Some(text) = selection {
            self.copy_text(ctx, &text);
            true
        } else {
            false
        }
    }

    /// Ctrl-C copies a selection and otherwise sends an interrupt, matching
    /// the terminal's conventional behaviour. egui-winit turns Ctrl-C into
    /// `Event::Copy` before it reaches the hotkey handler, so both paths have
    /// to go through this helper.
    fn intelligent_ctrl_c(&mut self, ctx: &egui::Context) {
        if self.copy_selection(ctx) {
            if let Some(pane) = self.active_pane_mut() {
                pane.screen.clear_selection();
            }
        } else {
            self.send_to_terminal(&[0x03]);
        }
    }

    fn paste_into_pane(&mut self, ctx: &egui::Context, tab_id: u64, pane_id: u64) {
        let Some(text) = self.read_clipboard() else {
            self.toast(ToastKind::Warning, "Clipboard is empty", "");
            return;
        };
        let warn = self.config.config.terminal.warn_on_multiline_paste
            && text.chars().filter(|ch| *ch == '\n' || *ch == '\r').count() > 0;
        if warn {
            self.confirm = Some(ConfirmState {
                title: "Paste multiple lines".into(),
                message: format!(
                    "The clipboard contains {} lines. Paste it into the terminal?",
                    text.lines().count().max(1)
                ),
                label: "Paste".into(),
                action: ConfirmAction::Paste {
                    tab_id,
                    pane_id,
                    text,
                },
            });
        } else {
            self.paste_now(tab_id, pane_id, &text, ctx);
        }
    }

    fn paste_now(&mut self, tab_id: u64, pane_id: u64, text: &str, _ctx: &egui::Context) {
        let config = self.config.config.clone();
        let Some(tab) = self.tab_mut_by_id(tab_id) else {
            return;
        };
        let Some(pane) = tab.pane_mut(pane_id) else {
            return;
        };
        terminal_view::paste_into(pane, text, &config);
    }

    // -----------------------------------------------------------------------
    // Keyboard

    fn process_keyboard(&mut self, ctx: &egui::Context) {
        let modal = self.modal_open();
        let search_focused = self.search_has_focus(ctx);
        if self.terminal_focused && !modal && !search_focused {
            // egui turns Tab and arrow keys into widget-focus navigation. In a
            // terminal those keys belong to the shell; clear any focus the
            // previous frame's navigation placed on a background button.
            ctx.memory_mut(|memory| memory.stop_text_input());
        }
        let text_input = ctx.wants_keyboard_input();
        let events = ctx.input(|i| i.events.clone());
        let mut hotkey_paste = false;
        for event in events {
            match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    repeat,
                    ..
                } => {
                    if key == Key::Escape {
                        if self.context_menu.is_some() {
                            self.context_menu = None;
                            continue;
                        }
                        if self.tab_context.is_some() {
                            self.tab_context = None;
                            continue;
                        }
                        if self.selector.is_some() {
                            self.selector = None;
                            continue;
                        }
                        if self.palette.is_some() {
                            self.palette = None;
                            continue;
                        }
                        if self.rename.is_some() {
                            self.rename = None;
                            continue;
                        }
                        if self.confirm.is_some() {
                            self.confirm = None;
                            continue;
                        }
                        if self.editor.is_some() {
                            self.editor = None;
                            continue;
                        }
                        if self.settings.open {
                            self.settings.open = false;
                            continue;
                        }
                        if self.show_welcome {
                            self.show_welcome = false;
                            continue;
                        }
                        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                            if let Some(pane) = tab.active_mut() {
                                if pane.screen.search.open {
                                    pane.screen.search.open = false;
                                    pane.screen.search.clear();
                                    continue;
                                }
                            }
                        }
                    }
                    if !modal && !text_input {
                        if let Some(action) = self
                            .hotkeys
                            .find(&modifiers, key)
                            .map(str::to_string)
                        {
                            if action == "paste" {
                                hotkey_paste = true;
                            }
                            self.handle_hotkey_action(ctx, &action);
                            continue;
                        }
                    }
                    if !modal && !text_input && self.terminal_focused {
                        if let Some(tab) = self.tabs.get(self.active_tab) {
                            if let Some(pane) = tab.active() {
                                let mode = pane.screen.mode();
                                if let Some(bytes) = encode_key(
                                    key,
                                    &modifiers,
                                    mode,
                                    self.config.config.terminal.alt_is_meta,
                                ) {
                                    self.send_to_terminal(&bytes);
                                }
                            }
                        }
                    } else {
                        let _ = repeat;
                    }
                }
                egui::Event::Copy => {
                    if !modal && !text_input && self.terminal_focused {
                        if cfg!(target_os = "macos") {
                            // Cmd-C is a plain copy on macOS. Ctrl-C still
                            // arrives as a key event and is handled above.
                            self.copy_selection(ctx);
                        } else {
                            let explicit_copy = ctx.input(|i| {
                                i.modifiers.shift || i.keys_down.contains(&Key::Insert)
                            });
                            if explicit_copy {
                                self.copy_selection(ctx);
                            } else {
                                self.intelligent_ctrl_c(ctx);
                            }
                        }
                    }
                }
                egui::Event::Cut => {
                    if !modal && !text_input && self.terminal_focused && !cfg!(target_os = "macos")
                    {
                        // Ctrl-X is a terminal control character, not a cut.
                        self.send_to_terminal(&[0x18]);
                    }
                }
                egui::Event::Text(text) => {
                    if !modal && !text_input && self.terminal_focused {
                        let bytes = input::encode_text(
                            &text,
                            &ctx.input(|i| i.modifiers),
                            self.config.config.terminal.alt_is_meta,
                        );
                        self.send_to_terminal(&bytes);
                    }
                }
                egui::Event::Paste(text) => {
                    if !modal && !text_input && self.terminal_focused && !hotkey_paste {
                        if let Some(tab) = self.tabs.get(self.active_tab) {
                            if let Some(pane) = tab.active() {
                                let tab_id = tab.id;
                                let pane_id = pane.id;
                                self.paste_into_pane(ctx, tab_id, pane_id);
                                let _ = text;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn send_to_terminal(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let scroll = self.config.config.terminal.scroll_on_input;
        let mut targets: Vec<(usize, u64)> = Vec::new();
        if self.broadcast_all_tabs {
            for (tab_index, tab) in self.tabs.iter().enumerate() {
                for pane in &tab.panes {
                    targets.push((tab_index, pane.id));
                }
            }
        } else if let Some(tab_index) = self.tabs.get(self.active_tab).map(|_| self.active_tab) {
            let tab = &self.tabs[tab_index];
            if tab.broadcast {
                for pane in &tab.panes {
                    targets.push((tab_index, pane.id));
                }
            } else {
                targets.push((tab_index, tab.active_pane));
            }
        }
        for (tab_index, pane_id) in targets {
            if let Some(pane) = self.tabs[tab_index].pane_mut(pane_id) {
                pane.write(bytes);
                if scroll {
                    pane.screen.scroll_to_bottom();
                }
            }
        }
    }

    fn handle_hotkey_action(&mut self, ctx: &egui::Context, action: &str) {
        if let Some(command) = action.strip_prefix("plugin:") {
            if let Some(command) = self
                .plugin_host
                .commands
                .iter()
                .find(|item| item.id == command)
                .cloned()
            {
                if let Some(result) = self.plugin_host.invoke(&command) {
                    self.handle_plugin_result(ctx, &result);
                }
            }
            return;
        }
        if let Some(profile_id) = action.strip_prefix("profile:") {
            if let Some(profile) = self.resolve_profile(profile_id) {
                self.launch_profile(profile, SelectorMode::OpenTab, ctx);
            }
            return;
        }
        match action {
            "new-tab" => {
                if let Some(profile) = self.default_profile() {
                    self.launch_profile(profile, SelectorMode::OpenTab, ctx);
                }
            }
            "close-tab" => {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    self.request_close_tab(tab.id, false, ctx);
                }
            }
            "reopen-tab" => self.reopen_tab(),
            "next-tab" | "next-mru-tab" => {
                if !self.tabs.is_empty() {
                    let next = if self.active_tab + 1 < self.tabs.len() {
                        self.active_tab + 1
                    } else if self.config.config.appearance.cycle_tabs {
                        0
                    } else {
                        self.active_tab
                    };
                    self.set_active_tab(next);
                }
            }
            "previous-tab" | "previous-mru-tab" => {
                if !self.tabs.is_empty() {
                    let previous = if self.active_tab > 0 {
                        self.active_tab - 1
                    } else if self.config.config.appearance.cycle_tabs {
                        self.tabs.len() - 1
                    } else {
                        self.active_tab
                    };
                    self.set_active_tab(previous);
                }
            }
            "toggle-last-tab" => {
                if let Some(previous) = self.previous_tab {
                    let current = self.active_tab;
                    self.set_active_tab(previous);
                    self.previous_tab = Some(current);
                }
            }
            "move-tab-left" => {
                if self.active_tab > 0 {
                    self.move_tab(self.active_tab, self.active_tab - 1);
                }
            }
            "move-tab-right" => {
                if self.active_tab + 1 < self.tabs.len() {
                    self.move_tab(self.active_tab, self.active_tab + 1);
                }
            }
            "duplicate-tab" => self.duplicate_tab(self.active_tab),
            "pin-tab" => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    tab.pinned = !tab.pinned;
                }
                self.mark_recovery_dirty();
            }
            "rename-tab" => {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    self.rename = Some(RenameState {
                        tab_id: tab.id,
                        value: tab.title(&self.config.config),
                        focus: true,
                    });
                }
            }
            "restart-tab" | "reconnect-tab" => self.restart_tab(self.active_tab),
            "explode-tab" => self.explode_tab(self.active_tab),
            "combine-tabs" => self.combine_tabs(self.active_tab),
            "toggle-fullscreen" => {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
            }
            "command-selector" => {
                self.palette = Some(CommandPalette {
                    query: String::new(),
                    selected: 0,
                    focus: true,
                    opened: Instant::now(),
                });
            }
            "profile-selector" => {
                self.open_selector(SelectorMode::OpenTab);
            }
            "switch-profile" => self.open_selector(SelectorMode::ReplaceTab),
            "copy" => {
                if self.copy_selection(ctx) {
                    if let Some(pane) = self.active_pane_mut() {
                        pane.screen.clear_selection();
                    }
                }
            }
            "paste" => {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    let tab_id = tab.id;
                    let pane_id = tab.active_pane;
                    self.paste_into_pane(ctx, tab_id, pane_id);
                }
            }
            "select-all" => {
                if let Some(pane) = self.active_pane_mut() {
                    pane.screen.select_all();
                }
            }
            "clear" => {
                if let Some(pane) = self.active_pane_mut() {
                    pane.screen.clear_buffer();
                }
            }
            "search" => {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    if let Some(pane) = tab.active() {
                        let _pane_id = pane.id;
                        if let Some(pane) = self.active_pane_mut() {
                            pane.screen.search.open = true;
                            pane.screen.search.focus_requested = true;
                            pane.screen.search.invalidate();
                        }
                    }
                }
            }
            "zoom-in" => self.zoom = (self.zoom * 1.1).clamp(0.4, 4.0),
            "zoom-out" => self.zoom = (self.zoom / 1.1).clamp(0.4, 4.0),
            "reset-zoom" => self.zoom = 1.0,
            "copy-current-path" => {
                if let Some(pane) = self.active_pane() {
                    if let Some(cwd) = pane.current_cwd() {
                        let text = cwd.display().to_string();
                        self.copy_text(ctx, &text);
                    }
                }
            }
            "ctrl-c" => self.intelligent_ctrl_c(ctx),
            "home" => {
                if let Some(pane) = self.active_pane() {
                    let bytes = input::encode_key(
                        Key::Home,
                        &egui::Modifiers::default(),
                        pane.screen.mode(),
                        self.config.config.terminal.alt_is_meta,
                    );
                    if let Some(bytes) = bytes {
                        self.send_to_terminal(&bytes);
                    }
                }
            }
            "end" => {
                if let Some(pane) = self.active_pane() {
                    let bytes = input::encode_key(
                        Key::End,
                        &egui::Modifiers::default(),
                        pane.screen.mode(),
                        self.config.config.terminal.alt_is_meta,
                    );
                    if let Some(bytes) = bytes {
                        self.send_to_terminal(&bytes);
                    }
                }
            }
            "previous-word" => self.send_to_terminal(b"\x1b[1;5D"),
            "next-word" => self.send_to_terminal(b"\x1b[1;5C"),
            "delete-previous-word" => self.send_to_terminal(&[0x17]),
            "delete-line" => self.send_to_terminal(&[0x15]),
            "delete-next-word" => self.send_to_terminal(b"\x1bd"),
            "insert-new-line" => self.send_to_terminal(b"\x1b\r"),
            "pane-focus-all" => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    tab.broadcast = !tab.broadcast;
                    let state = if tab.broadcast { "on" } else { "off" };
                    self.toast(
                        ToastKind::Info,
                        "Broadcast input",
                        format!("Broadcast to all panes is {state}"),
                    );
                }
            }
            "focus-all-tabs" => {
                self.broadcast_all_tabs = !self.broadcast_all_tabs;
                let state = if self.broadcast_all_tabs { "on" } else { "off" };
                self.toast(
                    ToastKind::Info,
                    "Broadcast input",
                    format!("Broadcast to all tabs is {state}"),
                );
            }
            "scroll-to-top" => {
                if let Some(pane) = self.active_pane_mut() {
                    pane.screen.scroll_to_top();
                }
            }
            "scroll-page-up" => {
                if let Some(pane) = self.active_pane_mut() {
                    pane.screen.scroll_pages(-1);
                }
            }
            "scroll-up" => {
                if let Some(pane) = self.active_pane_mut() {
                    pane.screen.scroll(3);
                }
            }
            "scroll-down" => {
                if let Some(pane) = self.active_pane_mut() {
                    pane.screen.scroll(-3);
                }
            }
            "scroll-page-down" => {
                if let Some(pane) = self.active_pane_mut() {
                    pane.screen.scroll_pages(1);
                }
            }
            "scroll-to-bottom" => {
                if let Some(pane) = self.active_pane_mut() {
                    pane.screen.scroll_to_bottom();
                }
            }
            "split-right" => self.split_active(SplitAxis::Horizontal, false),
            "split-left" => self.split_active(SplitAxis::Horizontal, true),
            "split-bottom" => self.split_active(SplitAxis::Vertical, false),
            "split-top" => self.split_active(SplitAxis::Vertical, true),
            "close-pane" => {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    let tab_id = tab.id;
                    let pane_id = tab.active_pane;
                    self.close_pane(tab_id, pane_id, ctx);
                }
            }
            "pane-maximize" => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    let active = tab.active_pane;
                    tab.maximized = if tab.maximized == Some(active) {
                        None
                    } else {
                        Some(active)
                    };
                }
            }
            "pane-nav-left" => self.focus_pane_direction(Direction::Left),
            "pane-nav-right" => self.focus_pane_direction(Direction::Right),
            "pane-nav-up" => self.focus_pane_direction(Direction::Up),
            "pane-nav-down" => self.focus_pane_direction(Direction::Down),
            "pane-nav-next" => self.focus_pane_index(true),
            "pane-nav-previous" => self.focus_pane_index(false),
            "pane-increase-vertical" => self.resize_pane(1.0, SplitAxis::Vertical),
            "pane-decrease-vertical" => self.resize_pane(-1.0, SplitAxis::Vertical),
            "pane-increase-horizontal" => self.resize_pane(1.0, SplitAxis::Horizontal),
            "pane-decrease-horizontal" => self.resize_pane(-1.0, SplitAxis::Horizontal),
            "disconnect-tab" => self.disconnect_tab(),
            "restart-ssh-session" => self.restart_kind("ssh"),
            "restart-serial-session" => self.restart_kind("serial"),
            "restart-telnet-session" => self.restart_kind("telnet"),
            "serial" => self.open_selector(SelectorMode::Serial),
            "open-sftp" => self.open_sftp(),
            "settings" => self.open_settings(),
            "toggle-window" => self.toggle_window(ctx),
            "new-window" => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe)
                        .arg("--new-window")
                        .spawn();
                }
            }
            "quit" => {
                if self.tabs.iter().any(|tab| tab.has_open_sessions()) {
                    self.confirm = Some(ConfirmState {
                        title: "Quit TabiR".into(),
                        message: "Open terminal sessions will be disconnected.".into(),
                        label: "Quit".into(),
                        action: ConfirmAction::Quit,
                    });
                } else {
                    self.request_quit = true;
                }
            }
            action if action.starts_with("tab-") => {
                if let Ok(number) = action[4..].parse::<usize>() {
                    if number >= 1 && number <= self.tabs.len() {
                        self.set_active_tab(number - 1);
                    }
                }
            }
            action if action.starts_with("pane-nav-") => {
                if let Ok(number) = action["pane-nav-".len()..].parse::<usize>() {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        if let Some(pane) = tab.layout.nth_pane(number.saturating_sub(1)) {
                            tab.active_pane = pane;
                            self.terminal_focused = true;
                        }
                    }
                }
            }
            action if action.starts_with("debug-") => self.debug_action(action),
            _ => {}
        }
    }

    fn handle_plugin_result(&mut self, ctx: &egui::Context, result: &str) {
        if let Some(message) = result.strip_prefix("notify:") {
            self.toast(ToastKind::Info, "Plugin", message);
        } else if let Some(url) = result.strip_prefix("url:") {
            let _ = webbrowser::open(url);
        } else if let Some(action) = result.strip_prefix("command:") {
            self.handle_hotkey_action(ctx, action);
        } else if result == "new-tab" || result == "settings" {
            self.handle_hotkey_action(ctx, result);
        } else {
            self.handle_hotkey_action(ctx, result);
        }
    }

    fn open_selector(&mut self, mode: SelectorMode) {
        let provider = match mode {
            SelectorMode::Serial => "serial".to_string(),
            _ => self.config.config.default_quick_connect_provider.clone(),
        };
        self.selector = Some(ProfileSelector {
            mode,
            filter: String::new(),
            quick: String::new(),
            provider,
            focus: true,
        });
        self.active_selector_mode = mode;
    }

    fn split_active(&mut self, axis: SplitAxis, new_first: bool) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let tab_id = tab.id;
            let pane_id = tab.active_pane;
            self.split_pane(tab_id, pane_id, axis, new_first);
        }
    }

    fn resize_pane(&mut self, direction: f32, axis: SplitAxis) {
        let step = self.config.config.terminal.pane_resize_step * direction;
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.layout.adjust_ratio(tab.active_pane, step, axis);
        }
    }

    fn focus_pane_index(&mut self, next: bool) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let leaves = tab.layout.leaves();
            if leaves.len() < 2 {
                return;
            }
            let Some(current) = leaves.iter().position(|id| *id == tab.active_pane) else {
                return;
            };
            let index = if next {
                (current + 1) % leaves.len()
            } else if current == 0 {
                leaves.len() - 1
            } else {
                current - 1
            };
            tab.active_pane = leaves[index];
            self.terminal_focused = true;
        }
    }

    fn focus_pane_direction(&mut self, direction: Direction) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let current = tab.active_pane;
        let Some(current_rect) = self.pane_rects.get(&current).copied() else {
            return;
        };
        let mut best: Option<(u64, f32)> = None;
        for pane in &tab.panes {
            if pane.id == current {
                continue;
            }
            let Some(rect) = self.pane_rects.get(&pane.id).copied() else {
                continue;
            };
            let delta = rect.center() - current_rect.center();
            let qualifies = match direction {
                Direction::Left => delta.x < -4.0,
                Direction::Right => delta.x > 4.0,
                Direction::Up => delta.y < -4.0,
                Direction::Down => delta.y > 4.0,
            };
            if !qualifies {
                continue;
            }
            let primary = match direction {
                Direction::Left | Direction::Right => delta.x.abs(),
                Direction::Up | Direction::Down => delta.y.abs(),
            };
            let secondary = match direction {
                Direction::Left | Direction::Right => delta.y.abs(),
                Direction::Up | Direction::Down => delta.x.abs(),
            };
            let score = primary + secondary * 0.4;
            if best.is_none_or(|(_, best_score)| score < best_score) {
                best = Some((pane.id, score));
            }
        }
        if let Some((id, _)) = best {
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                tab.active_pane = id;
            }
            self.terminal_focused = true;
        }
    }

    fn disconnect_tab(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        for pane in &mut tab.panes {
            if let Some(mut session) = pane.session.take() {
                session.close();
            }
            pane.status = crate::ui::tabs::PaneStatus::Exited;
            pane.feed_service_message("Disconnected");
        }
    }

    fn restart_kind(&mut self, kind: &str) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let Some(pane) = tab.active_mut() else {
            return;
        };
        if pane.profile.kind != kind {
            self.toast(
                ToastKind::Warning,
                "Wrong profile type",
                format!("The active pane is not a {kind} session"),
            );
            return;
        }
        let config = self.config.config.clone();
        pane.restart(&config);
        self.mark_recovery_dirty();
    }

    fn open_sftp(&mut self) {
        let Some(profile) = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| tab.active())
            .map(|pane| pane.profile.clone())
        else {
            return;
        };
        if profile.kind != "ssh" {
            self.toast(
                ToastKind::Warning,
                "SFTP",
                "Open an SSH tab first to start an SFTP session",
            );
            return;
        }
        let TypedOptions::Ssh(options) = profile.typed_options(&self.config.config) else {
            return;
        };
        let target = if options.user.is_empty() {
            options.host.clone()
        } else {
            format!("{}@{}", options.user, options.host)
        };
        let mut local = LocalOptions::default();
        local.command = "sftp".into();
        local.args = vec!["-P".into(), options.port.to_string(), target];
        let sftp_name = format!("SFTP {}", profile.name);
        let mut sftp = Profile::new("local", &sftp_name);
        sftp.options = serde_yaml::to_value(&local).unwrap_or_default();
        sftp.icon = Some("network".into());
        sftp.is_builtin = false;
        self.open_tab_with_profile(sftp, None);
    }

    fn active_pane(&self) -> Option<&Pane> {
        self.tabs.get(self.active_tab).and_then(|tab| tab.active())
    }

    fn active_pane_mut(&mut self) -> Option<&mut Pane> {
        self.tabs.get_mut(self.active_tab).and_then(|tab| tab.active_mut())
    }

    fn debug_action(&mut self, action: &str) {
        let Some(text) = self.active_pane().map(Pane::save_output) else {
            return;
        };
        match action {
            "debug-copy-output" | "debug-copy-state" => {
                if let Some(clipboard) = self.clipboard.as_mut() {
                    let _ = clipboard.set_text(text);
                }
                self.toast(ToastKind::Success, "Terminal output copied", "");
            }
            "debug-save-output" | "debug-save-state" => {
                let path = self
                    .config_dir
                    .join(format!("terminal-output-{}.txt", crate::core::util::random_id()));
                match std::fs::write(&path, text) {
                    Ok(()) => self.toast(
                        ToastKind::Success,
                        "Terminal output saved",
                        path.display().to_string(),
                    ),
                    Err(error) => self.toast(ToastKind::Error, "Could not save output", error.to_string()),
                }
            }
            "debug-paste-output" | "debug-paste-state" => {
                if let Some(text) = self.read_clipboard() {
                    if let Some(pane) = self.active_pane_mut() {
                        let _ = pane.screen.feed(text.as_bytes());
                    }
                }
            }
            "debug-load-output" | "debug-load-state" => {
                let path = self.config_dir.join("terminal-output.txt");
                match std::fs::read(&path) {
                    Ok(data) => {
                        if let Some(pane) = self.active_pane_mut() {
                            let _ = pane.screen.feed(&data);
                        }
                    }
                    Err(error) => self.toast(
                        ToastKind::Error,
                        "Could not load output",
                        format!("{}: {error}", path.display()),
                    ),
                }
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------
    // Persistence

    fn mark_config_dirty(&mut self) {
        self.config.mark_dirty();
        self.config_changed_at = Some(Instant::now());
    }

    fn save_config_if_due(&mut self) {
        if !self.config.dirty {
            return;
        }
        let due = self
            .config_changed_at
            .map(|at| at.elapsed() > Duration::from_millis(900))
            .unwrap_or(false);
        if due && self.last_save.elapsed() > Duration::from_millis(900) {
            match self.config.save() {
                Ok(()) => {
                    self.last_save = Instant::now();
                    self.config_changed_at = None;
                }
                Err(error) => {
                    self.toast(
                        ToastKind::Error,
                        "Could not save configuration",
                        error.to_string(),
                    );
                    self.config_changed_at = Some(Instant::now());
                }
            }
        }
    }

    fn mark_recovery_dirty(&mut self) {
        self.recovery_dirty = true;
        self.recovery_at = Some(Instant::now());
    }

    fn recovery_path(&self) -> PathBuf {
        self.config_dir.join("recovery.json")
    }

    fn current_local_cwd(&self) -> Option<PathBuf> {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            if let Some(pane) = tab.active() {
                if pane.profile.kind == "local" {
                    if let Some(cwd) = pane.current_cwd() {
                        return Some(cwd);
                    }
                }
            }
        }
        for tab in &self.tabs {
            for pane in &tab.panes {
                if pane.profile.kind == "local" {
                    if let Some(cwd) = pane.current_cwd() {
                        return Some(cwd);
                    }
                }
            }
        }
        None
    }

    fn save_recovery_now(&mut self) {
        let last_cwd = self.current_local_cwd().or_else(|| self.recovery_last_cwd());
        let mut tabs = Vec::new();
        if self.config.config.recover_tabs {
            for tab in &self.tabs {
                let panes = tab
                    .panes
                    .iter()
                    .map(|pane| RecoveredPane {
                        id: pane.id,
                        cwd: pane.current_cwd(),
                        profile: pane.profile.clone(),
                    })
                    .collect();
                tabs.push(RecoveredTab {
                    title: tab.user_title.clone(),
                    color: tab.color.map(theme::hex),
                    active_pane: tab.active_pane,
                    layout: tab.layout.clone(),
                    panes,
                });
            }
        }
        let state = RecoveryState {
            columns: self.terminal_size.0,
            rows: self.terminal_size.1,
            last_cwd,
            tabs,
        };
        match serde_json::to_string(&state) {
            Ok(json) => {
                let path = self.recovery_path();
                if let Err(error) = std::fs::write(&path, json) {
                    log::warn!("Could not save recovery state: {error}");
                } else {
                    self.recovery_dirty = false;
                    self.recovery_at = None;
                }
            }
            Err(error) => log::warn!("Could not serialize recovery state: {error}"),
        }
    }

    fn save_recovery_if_due(&mut self) {
        if !self.recovery_dirty {
            return;
        }
        if self
            .recovery_at
            .is_some_and(|at| at.elapsed() > Duration::from_secs(2))
        {
            self.save_recovery_now();
        }
    }

    fn restore_recovery(&mut self) -> bool {
        let path = self.recovery_path();
        let Ok(source) = std::fs::read_to_string(&path) else {
            return false;
        };
        let Ok(state) = serde_json::from_str::<RecoveryState>(&source) else {
            log::warn!("Could not parse recovery state at {}", path.display());
            return false;
        };
        if state.tabs.is_empty() {
            return false;
        }
        self.terminal_size = (state.columns.max(20), state.rows.max(4));
        let fallback_cwd = state.last_cwd;
        let mut restored = 0;
        for recovered in state.tabs {
            let mut panes = Vec::new();
            let mut mapping = HashMap::new();
            for pane in recovered.panes {
                let new_id = self.next_pane_id;
                self.next_pane_id += 1;
                mapping.insert(pane.id, new_id);
                let cwd = pane.cwd.or_else(|| fallback_cwd.clone());
                panes.push(Pane::new(
                    new_id,
                    pane.profile,
                    &self.config.config,
                    self.terminal_size.0,
                    self.terminal_size.1,
                    cwd.as_deref(),
                ));
            }
            if panes.is_empty() {
                continue;
            }
            let layout = clone_layout(&recovered.layout, &mapping);
            let active = mapping
                .get(&recovered.active_pane)
                .copied()
                .unwrap_or_else(|| layout.leaves().first().copied().unwrap_or(1));
            let tab_id = self.next_tab_id;
            self.next_tab_id += 1;
            let mut tab = Tab::from_panes(tab_id, panes, layout);
            tab.user_title = recovered.title;
            tab.color = recovered
                .color
                .as_deref()
                .and_then(schemes::parse_color);
            tab.active_pane = active;
            tab.ever_active = false;
            self.tabs.push(tab);
            restored += 1;
        }
        if restored > 0 {
            self.active_tab = 0;
            if let Some(tab) = self.tabs.get_mut(0) {
                tab.ever_active = true;
            }
            self.terminal_focused = true;
            true
        } else {
            false
        }
    }

    fn toast(&mut self, kind: ToastKind, title: impl Into<String>, body: impl Into<String>) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(Toast {
            id,
            title: title.into(),
            body: body.into(),
            kind,
            created: Instant::now(),
            osc_id: None,
        });
        if self.toasts.len() > 20 {
            self.toasts.remove(0);
        }
    }

    fn toast_with_osc(
        &mut self,
        kind: ToastKind,
        title: &str,
        body: &str,
        osc_id: Option<String>,
    ) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(Toast {
            id,
            title: title.to_string(),
            body: body.to_string(),
            kind,
            created: Instant::now(),
            osc_id,
        });
        if self.toasts.len() > 20 {
            self.toasts.remove(0);
        }
    }

    fn search_has_focus(&self, ctx: &egui::Context) -> bool {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return false;
        };
        let focused = ctx.memory(|memory| memory.focused());
        focused.is_some_and(|id| {
            tab.panes.iter().any(|pane| {
                pane.screen.search.open && id == egui::Id::new(("search", pane.id))
            })
        })
    }

    fn modal_open(&self) -> bool {
        self.settings.open
            || self.editor.is_some()
            || self.selector.is_some()
            || self.palette.is_some()
            || self.context_menu.is_some()
            || self.tab_context.is_some()
            || self.rename.is_some()
            || self.confirm.is_some()
            || self.show_welcome
    }

    fn window_title(&self) -> String {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            format!("{} — TabiR", tab.title(&self.config.config))
        } else {
            "TabiR".to_string()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Left,
    Right,
    Up,
    Down,
}

fn tab_bar_height(config: &Config) -> f32 {
    (52.0 * config.appearance.spaciness).clamp(38.0, 72.0)
}

fn terminal_grid_size(
    ctx: &egui::Context,
    config: &Config,
    rect: Rect,
    zoom: f32,
) -> (u16, u16) {
    let (cell_w, base_cell_h) = theme::cell_size(ctx, &theme::term_font(config, zoom));
    let cell_h = base_cell_h + config.terminal.line_padding.clamp(0.0, 12.0);
    let columns =
        ((rect.width() - 4.0 - terminal_view::SCROLLBAR_WIDTH).max(cell_w) / cell_w).floor() as u16;
    let rows = ((rect.height() - 4.0).max(cell_h) / cell_h).floor() as u16;
    (columns.max(20), rows.max(4))
}

fn initial_terminal_size(
    ctx: &egui::Context,
    config: &Config,
    zoom: f32,
) -> (u16, u16) {
    let screen = ctx.screen_rect();
    let bar = tab_bar_height(config);
    let terminal_rect = if config.appearance.tabs_location == "bottom" {
        Rect::from_min_max(
            screen.min,
            Pos2::new(screen.right(), screen.bottom() - bar),
        )
    } else {
        Rect::from_min_max(
            Pos2::new(screen.left(), screen.top() + bar),
            screen.max,
        )
    };
    terminal_grid_size(ctx, config, terminal_rect, zoom)
}

fn draw_layout(
    ui: &mut Ui,
    rect: Rect,
    layout: &mut PaneLayout,
    panes: &mut [Pane],
    active: u64,
    maximized: Option<u64>,
    pane_rects: &mut HashMap<u64, Rect>,
    base: &PaneUiContext<'_>,
    actions: &mut Vec<(u64, TerminalUiAction)>,
) {
    if let Some(maximized) = maximized {
        if let Some(pane) = panes.iter_mut().find(|pane| pane.id == maximized) {
            let pane_ctx = PaneUiContext {
                config: base.config,
                theme: base.theme,
                font: base.font.clone(),
                focused: base.focused,
                now: base.now,
                show_toolbar: base.show_toolbar,
                multi_pane: base.multi_pane,
                tab_color: base.tab_color,
            };
            terminal_view::draw_pane(ui, rect, pane, &pane_ctx, actions);
            pane_rects.insert(pane.id, rect);
        }
        return;
    }
    match layout {
        PaneLayout::Leaf { pane } => {
            if let Some(pane) = panes.iter_mut().find(|item| item.id == *pane) {
                let pane_ctx = PaneUiContext {
                    config: base.config,
                    theme: base.theme,
                    font: base.font.clone(),
                    focused: base.focused && pane.id == active,
                    now: base.now,
                    show_toolbar: base.show_toolbar,
                    multi_pane: base.multi_pane,
                    tab_color: base.tab_color,
                };
                terminal_view::draw_pane(ui, rect, pane, &pane_ctx, actions);
                pane_rects.insert(pane.id, rect);
            }
        }
        PaneLayout::Split {
            id,
            axis,
            ratio,
            first,
            second,
        } => {
            let gap = 5.0;
            let (first_rect, second_rect, splitter_rect) = match axis {
                SplitAxis::Horizontal => {
                    let width = (rect.width() - gap).max(0.0);
                    let first_width = width * *ratio;
                    (
                        Rect::from_min_size(rect.min, Vec2::new(first_width, rect.height())),
                        Rect::from_min_size(
                            Pos2::new(rect.left() + first_width + gap, rect.top()),
                            Vec2::new(width - first_width, rect.height()),
                        ),
                        Rect::from_min_size(
                            Pos2::new(rect.left() + first_width, rect.top()),
                            Vec2::new(gap, rect.height()),
                        ),
                    )
                }
                SplitAxis::Vertical => {
                    let height = (rect.height() - gap).max(0.0);
                    let first_height = height * *ratio;
                    (
                        Rect::from_min_size(rect.min, Vec2::new(rect.width(), first_height)),
                        Rect::from_min_size(
                            Pos2::new(rect.left(), rect.top() + first_height + gap),
                            Vec2::new(rect.width(), height - first_height),
                        ),
                        Rect::from_min_size(
                            Pos2::new(rect.left(), rect.top() + first_height),
                            Vec2::new(rect.width(), gap),
                        ),
                    )
                }
            };
            draw_layout(
                ui,
                first_rect,
                first,
                panes,
                active,
                None,
                pane_rects,
                base,
                actions,
            );
            draw_layout(
                ui,
                second_rect,
                second,
                panes,
                active,
                None,
                pane_rects,
                base,
                actions,
            );
            let response = ui.interact(
                splitter_rect,
                Id::new(("splitter", *id)),
                Sense::drag(),
            );
            if response.dragged() {
                if let Some(pos) = response.interact_pointer_pos() {
                    let new_ratio = match axis {
                        SplitAxis::Horizontal => {
                            (pos.x - rect.left()) / rect.width().max(1.0)
                        }
                        SplitAxis::Vertical => {
                            (pos.y - rect.top()) / rect.height().max(1.0)
                        }
                    };
                    *ratio = new_ratio.clamp(0.08, 0.92);
                }
            }
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(match axis {
                    SplitAxis::Horizontal => egui::CursorIcon::ResizeHorizontal,
                    SplitAxis::Vertical => egui::CursorIcon::ResizeVertical,
                });
                ui.painter().rect_filled(
                    splitter_rect,
                    egui::CornerRadius::ZERO,
                    base.theme.accent.gamma_multiply(0.45),
                );
            } else {
                ui.painter().rect_filled(
                    splitter_rect,
                    egui::CornerRadius::ZERO,
                    base.theme.panel,
                );
            }
        }
    }
}

fn find_group_profile(
    group: &crate::core::profiles::ProfileGroup,
    id: &str,
) -> Option<Profile> {
    group
        .profiles
        .iter()
        .find(|profile| profile.id == id)
        .cloned()
}

fn profile_label(profile: &Profile) -> String {
    let kind = match profile.kind.as_str() {
        "ssh" => "SSH",
        "serial" => "SER",
        "telnet" => "TEL",
        "local" => ">_",
        _ => "APP",
    };
    let mut label = format!("{kind:>3}  {}", profile.name);
    if let TypedOptions::Ssh(options) = profile.typed_options(&Config::default()) {
        if !options.host.is_empty() {
            label.push_str(&format!("  ·  {}@{}", options.user, options.host));
        }
    }
    if profile.is_builtin {
        label.push_str("   (built-in)");
    }
    label
}

impl eframe::App for TabirApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let mut color = self.theme.background.to_normalized_gamma_f32();
        color[3] = 1.0;
        color
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.frame_count == 0 {
            // Fonts, the viewport and the tab-bar height are only known once
            // egui has started. Spawn the first session at its final grid size
            // so full-screen programs do not have to resize immediately after
            // startup (which can leave their hardware cursor misplaced).
            self.terminal_size = initial_terminal_size(ctx, &self.config.config, self.zoom);
            self.startup(ctx);
        }
        self.frame_count += 1;
        if self.frame_count == 1 {
            let rect = ctx.screen_rect();
            log::info!(
                "first frame: screen {}x{}, {} tab(s), {} pane(s)",
                rect.width(),
                rect.height(),
                self.tabs.len(),
                self.tabs.iter().map(|tab| tab.layout.pane_count()).sum::<usize>()
            );
            if self.cli.hidden && self.global_hotkey.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                self.window_visible = false;
                self.hidden_applied = true;
            } else if self.cli.hidden {
                self.toast(
                    ToastKind::Warning,
                    "Hidden startup ignored",
                    "No global toggle-window hotkey is registered.",
                );
            }
        }
        self.process_global_hotkey(ctx);
        if self.request_quit {
            self.request_quit = false;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let window_focused = ctx.input(|i| i.focused);
        if window_focused != self.window_focused {
            self.window_focused = window_focused;
            if window_focused {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    self.set_terminal_focus(Some((tab.id, tab.active_pane)));
                }
            } else {
                self.set_terminal_focus(None);
            }
        }
        self.poll_sessions(ctx);
        self.apply_pending_config(ctx);
        self.draw_tab_bar(ctx);
        self.draw_central(ctx);
        self.draw_overlays(ctx);
        self.process_keyboard(ctx);
        let title = self.window_title();
        if title != self.last_window_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.last_window_title = title;
        }
        self.save_config_if_due();
        self.save_recovery_if_due();
        if self.screenshot_path.is_some()
            && self.started.elapsed() > self.screenshot_delay
            && !self.screenshot_requested
        {
            self.screenshot_requested = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        if self.screenshot_path.is_some() {
            let screenshots: Vec<Arc<egui::ColorImage>> = ctx.input(|input| {
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                    .collect()
            });
            for image in screenshots {
                if let Some(path) = &self.screenshot_path {
                    let mut bytes = Vec::with_capacity(image.pixels.len() * 4);
                    for pixel in &image.pixels {
                        let [r, g, b, a] = pixel.to_array();
                        bytes.extend_from_slice(&[r, g, b, a]);
                    }
                    if let Some(buffer) =
                        image::RgbaImage::from_raw(image.size[0] as u32, image.size[1] as u32, bytes)
                    {
                        let _ = buffer.save(path);
                    }
                }
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.config.dirty {
            let _ = self.config.save();
        }
        self.save_recovery_now();
    }
}
