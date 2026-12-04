//! Tabs, panes and split layouts.

use std::path::PathBuf;

use alacritty_terminal::grid::Dimensions;
use std::time::{Duration, Instant};

use egui::Color32;
use serde::{Deserialize, Serialize};

use crate::backends;
use crate::core::config::Config;
use crate::core::profiles::{Profile, TypedOptions};
use crate::terminal::screen::{ScreenEvent, TerminalScreen};
use crate::terminal::session::{SessionEvent, SessionHandle, SessionKind};
use crate::ui::theme::WideFonts;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitAxis {
    /// Panes side by side.
    Horizontal,
    /// Panes stacked.
    Vertical,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum PaneLayout {
    Leaf {
        pane: u64,
    },
    Split {
        id: u64,
        axis: SplitAxis,
        ratio: f32,
        first: Box<PaneLayout>,
        second: Box<PaneLayout>,
    },
}

impl PaneLayout {
    pub fn leaf(pane: u64) -> Self {
        PaneLayout::Leaf { pane }
    }

    pub fn leaves(&self) -> Vec<u64> {
        let mut out = Vec::new();
        self.collect_leaves(&mut out);
        out
    }

    fn collect_leaves(&self, out: &mut Vec<u64>) {
        match self {
            PaneLayout::Leaf { pane } => out.push(*pane),
            PaneLayout::Split { first, second, .. } => {
                first.collect_leaves(out);
                second.collect_leaves(out);
            }
        }
    }

    /// Replace `target` with a split containing `new_pane`.
    pub fn split(
        &mut self,
        target: u64,
        new_pane: u64,
        split_id: u64,
        axis: SplitAxis,
        new_first: bool,
    ) -> bool {
        match self {
            PaneLayout::Leaf { pane } if *pane == target => {
                let old = PaneLayout::Leaf { pane: *pane };
                let new = PaneLayout::Leaf { pane: new_pane };
                let (first, second) = if new_first { (new, old) } else { (old, new) };
                *self = PaneLayout::Split {
                    id: split_id,
                    axis,
                    ratio: 0.5,
                    first: Box::new(first),
                    second: Box::new(second),
                };
                true
            }
            PaneLayout::Leaf { .. } => false,
            PaneLayout::Split { first, second, .. } => {
                first.split(target, new_pane, split_id, axis, new_first)
                    || second.split(target, new_pane, split_id, axis, new_first)
            }
        }
    }

    /// Remove a pane, promoting its sibling. Returns false if the pane is the
    /// only leaf.
    pub fn remove(&mut self, pane: u64) -> bool {
        let replacement = match self {
            PaneLayout::Leaf { .. } => None,
            PaneLayout::Split { first, second, .. } => {
                if matches!(**first, PaneLayout::Leaf { pane: p } if p == pane) {
                    Some((**second).clone())
                } else if matches!(**second, PaneLayout::Leaf { pane: p } if p == pane) {
                    Some((**first).clone())
                } else {
                    None
                }
            }
        };
        if let Some(replacement) = replacement {
            *self = replacement;
            return true;
        }
        match self {
            PaneLayout::Split { first, second, .. } => {
                first.remove(pane) || second.remove(pane)
            }
            PaneLayout::Leaf { .. } => false,
        }
    }

    /// Find the split that directly contains `pane` and adjust its ratio.
    pub fn adjust_ratio(&mut self, pane: u64, delta: f32, axis: SplitAxis) -> bool {
        match self {
            PaneLayout::Leaf { .. } => false,
            PaneLayout::Split { axis: split_axis, ratio, first, second, .. } => {
                let direct = *split_axis == axis
                    && (matches!(**first, PaneLayout::Leaf { pane: p } if p == pane)
                        || matches!(**second, PaneLayout::Leaf { pane: p } if p == pane));
                if direct {
                    let first_contains = first.contains(pane);
                    let effective = if first_contains { delta } else { -delta };
                    *ratio = (*ratio + effective).clamp(0.08, 0.92);
                    true
                } else {
                    first.adjust_ratio(pane, delta, axis)
                        || second.adjust_ratio(pane, delta, axis)
                }
            }
        }
    }

    pub fn pane_count(&self) -> usize {
        self.leaves().len()
    }

    pub fn contains(&self, pane: u64) -> bool {
        match self {
            PaneLayout::Leaf { pane: id } => *id == pane,
            PaneLayout::Split { first, second, .. } => {
                first.contains(pane) || second.contains(pane)
            }
        }
    }

    pub fn nth_pane(&self, index: usize) -> Option<u64> {
        self.leaves().get(index).copied()
    }
}

#[derive(Debug)]
pub enum PaneEvent {
    TitleChanged { initial: bool },
    CwdChanged,
    Bell,
    ClipboardStore(String),
    Notification(crate::terminal::osc::Notification),
    CloseNotification(String),
    Progress,
    Closed(Option<i32>),
    LinkHover(Option<String>),
    WideFonts(WideFonts),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneStatus {
    Connecting,
    Open,
    Exited,
    Error,
}

fn is_pwsh_name(value: &str) -> bool {
    let value = value.trim().trim_matches('"');
    let lower = value.to_ascii_lowercase();
    lower.ends_with("pwsh.exe")
        || lower.ends_with("pwsh")
        || lower.contains("\\pwsh.exe")
        || lower.contains("/pwsh.exe")
}

fn normalize_shell_title(title: &str) -> String {
    if is_pwsh_name(title) {
        "PWSH".to_string()
    } else {
        title.to_string()
    }
}

pub struct Pane {
    pub id: u64,
    pub profile: Profile,
    pub session: Option<SessionHandle>,
    pub screen: TerminalScreen,
    pub error: Option<String>,
    pub exit_message: Option<String>,
    pub title: Option<String>,
    title_events: u32,
    short_title: Option<String>,
    pub cwd: Option<PathBuf>,
    pub bell_flash_until: Option<Instant>,
    pub last_output: Instant,
    pub hover_link: Option<String>,
    pub scroll_accum: f32,
    pub status: PaneStatus,
    pub close_reported: bool,
    pub mouse_button: u8,
    wide_fonts_reported: WideFonts,
}

impl Pane {
    pub fn new(
        id: u64,
        profile: Profile,
        config: &Config,
        columns: u16,
        rows: u16,
        inherited_cwd: Option<&std::path::Path>,
    ) -> Self {
        let palette = profile
            .terminal_color_scheme(config)
            .unwrap_or_else(|| config.color_scheme().clone())
            .palette();
        let short_title = match profile.typed_options(config) {
            TypedOptions::Local(options) if is_pwsh_name(&options.command) => {
                Some("PWSH".to_string())
            }
            _ => None,
        };
        let mut pane = Self {
            id,
            profile,
            session: None,
            screen: TerminalScreen::new(
                config,
                columns as usize,
                rows as usize,
                palette,
            ),
            error: None,
            exit_message: None,
            title: None,
            title_events: 0,
            short_title,
            cwd: inherited_cwd.map(|path| path.to_path_buf()),
            bell_flash_until: None,
            last_output: Instant::now(),
            hover_link: None,
            scroll_accum: 0.0,
            status: PaneStatus::Connecting,
            close_reported: false,
            mouse_button: 3,
            wide_fonts_reported: WideFonts::None,
        };
        pane.start_session(config, inherited_cwd);
        pane
    }

    fn start_session(&mut self, config: &Config, inherited_cwd: Option<&std::path::Path>) {
        let columns = self.screen.columns() as u16;
        let rows = self.screen.rows() as u16;
        match backends::spawn(&self.profile, config, columns, rows, inherited_cwd) {
            Ok(mut session) => {
                for message in std::mem::take(&mut session.service_messages) {
                    self.feed_service_message(&message);
                }
                session.resize(columns, rows);
                self.session = Some(session);
                self.status = PaneStatus::Open;
                self.error = None;
            }
            Err(err) => {
                let message = format!("{err}");
                self.error = Some(message.clone());
                self.status = PaneStatus::Error;
                self.feed_error(&message);
            }
        }
    }

    pub fn restart(&mut self, config: &Config) {
        if let Some(mut session) = self.session.take() {
            session.close();
        }
        let columns = self.screen.columns() as usize;
        let rows = self.screen.rows() as usize;
        let palette = self
            .profile
            .terminal_color_scheme(config)
            .unwrap_or_else(|| config.color_scheme().clone())
            .palette();
        self.screen = TerminalScreen::new(config, columns, rows, palette);
        self.exit_message = None;
        self.error = None;
        self.close_reported = false;
        self.status = PaneStatus::Connecting;
        self.title = None;
        self.title_events = 0;
        let cwd = self.cwd.clone();
        self.start_session(config, cwd.as_deref());
    }

    pub fn resize(&mut self, columns: u16, rows: u16) {
        self.screen.resize(columns as usize, rows as usize);
        if let Some(session) = self.session.as_mut() {
            session.resize(columns, rows);
        }
    }

    pub fn write(&mut self, data: &[u8]) {
        if let Some(session) = self.session.as_mut() {
            session.send(data);
        }
    }

    pub fn write_raw(&mut self, data: &[u8]) {
        if let Some(session) = self.session.as_mut() {
            session.write_reply(data);
        }
    }

    pub fn is_open(&self) -> bool {
        self.session.as_ref().is_some_and(|session| session.is_open())
    }

    pub fn session_kind(&self) -> Option<SessionKind> {
        self.session.as_ref().map(|session| session.kind)
    }

    pub fn poll(&mut self) -> Vec<PaneEvent> {
        let mut events = Vec::new();
        let Some(mut session) = self.session.take() else {
            return events;
        };
        let (output, session_events) = session.poll_output();
        if !output.is_empty() {
            self.last_output = Instant::now();
            let wide_fonts = output_wide_fonts(&output);
            if !wide_fonts.is_empty() && !self.wide_fonts_reported.contains(wide_fonts) {
                self.wide_fonts_reported = self.wide_fonts_reported.union(wide_fonts);
                events.push(PaneEvent::WideFonts(wide_fonts));
            }
            for event in self.screen.feed(&output) {
                self.handle_screen_event(event, &mut events);
            }
        }
        for reply in self.screen.take_pty_writes() {
            session.write_reply(&reply);
        }
        self.session = Some(session);
        for event in session_events {
            match event {
                SessionEvent::Closed(code) => {
                    let message = match code {
                        Some(code) if code != 0 => format!("Process exited with code {code}"),
                        Some(_) => "Process exited".to_string(),
                        None => "Session closed".to_string(),
                    };
                    self.exit_message = Some(message.clone());
                    self.status = PaneStatus::Exited;
                    if !self.close_reported {
                        self.close_reported = true;
                        events.push(PaneEvent::Closed(code));
                    }
                    feed_banner(&mut self.screen, &self.profile, &message);
                }
                SessionEvent::ServiceMessage(message) => {
                    self.feed_service_message(&message);
                }
                SessionEvent::Error(message) => {
                    self.error = Some(message.clone());
                    self.feed_error(&message);
                }
            }
        }
        events
    }

    fn handle_screen_event(&mut self, event: ScreenEvent, events: &mut Vec<PaneEvent>) {
        match event {
            ScreenEvent::Title(title) => {
                let initial = self.title_events == 0;
                self.title_events = self.title_events.saturating_add(1);
                self.title = title.map(|title| normalize_shell_title(&title));
                events.push(PaneEvent::TitleChanged { initial });
            }
            ScreenEvent::Cwd(path) => {
                self.cwd = Some(path);
                events.push(PaneEvent::CwdChanged);
            }
            ScreenEvent::Bell => {
                self.bell_flash_until = Some(Instant::now() + Duration::from_millis(150));
                events.push(PaneEvent::Bell);
            }
            ScreenEvent::ClipboardStore(text) => {
                events.push(PaneEvent::ClipboardStore(text));
            }
            ScreenEvent::Notification(notification) => {
                events.push(PaneEvent::Notification(notification));
            }
            ScreenEvent::CloseNotification(id) => {
                events.push(PaneEvent::CloseNotification(id));
            }
            ScreenEvent::Progress(_) => events.push(PaneEvent::Progress),
            ScreenEvent::PromptMark(_) => {}
        }
    }

    pub fn feed_service_message(&mut self, message: &str) {
        feed_banner(&mut self.screen, &self.profile, message);
    }

    fn feed_error(&mut self, message: &str) {
        let text = format!("\r\n\x1b[97;41m ERROR \x1b[0m {message}\r\n");
        let _ = self.screen.feed(text.as_bytes());
    }

    pub fn bell_flashing(&self) -> bool {
        self.bell_flash_until.is_some_and(|until| Instant::now() < until)
    }

    pub fn current_cwd(&self) -> Option<PathBuf> {
        self.screen
            .cwd
            .clone()
            .or_else(|| self.session.as_ref().and_then(|session| session.cwd()))
            .or_else(|| self.cwd.clone())
    }

    pub fn title(&self, _config: &Config) -> String {
        if self.profile.disable_dynamic_title {
            return self
                .short_title
                .clone()
                .unwrap_or_else(|| self.profile.name.clone());
        }
        self.title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .or_else(|| self.short_title.clone())
            .unwrap_or_else(|| self.profile.name.clone())
    }

    pub fn set_palette(&mut self, config: &Config) {
        let palette = self
            .profile
            .terminal_color_scheme(config)
            .unwrap_or_else(|| config.color_scheme().clone())
            .palette();
        self.screen.set_palette(palette);
    }

    pub fn save_output(&self) -> String {
        let term = self.screen.term();
        let top = term.topmost_line().0;
        let bottom = term.bottommost_line().0;
        let mut out = String::new();
        let grid = term.grid();
        for line in top..=bottom {
            let row = &grid[alacritty_terminal::index::Line(line)];
            let mut text = String::new();
            for column in 0..grid.columns() {
                let cell = &row[alacritty_terminal::index::Column(column)];
                if cell.flags.contains(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                text.push(cell.c);
            }
            out.push_str(text.trim_end());
            out.push('\n');
        }
        out
    }
}

fn feed_banner(screen: &mut TerminalScreen, profile: &Profile, message: &str) {
    let label = match profile.kind.as_str() {
        "ssh" => " SSH ",
        "serial" => " SERIAL ",
        "telnet" => " TELNET ",
        _ => " TABIR ",
    };
    let message = message.replace('\n', "\r\n");
    let text = format!("\r\n\x1b[30;107m{label}\x1b[0m {message}\r\n");
    let _ = screen.feed(text.as_bytes());
}

pub struct Tab {
    pub id: u64,
    pub layout: PaneLayout,
    pub panes: Vec<Pane>,
    pub active_pane: u64,
    pub user_title: Option<String>,
    pub color: Option<Color32>,
    pub pinned: bool,
    pub has_activity: bool,
    pub ever_active: bool,
    pub broadcast: bool,
    pub maximized: Option<u64>,
    pub last_focus: Instant,
    pub created: Instant,
}

impl Tab {
    pub fn new(
        id: u64,
        pane_id: u64,
        profile: Profile,
        config: &Config,
        columns: u16,
        rows: u16,
        inherited_cwd: Option<&std::path::Path>,
    ) -> Self {
        let pane = Pane::new(pane_id, profile, config, columns, rows, inherited_cwd);
        let color = pane.profile.color.as_deref().and_then(|value| {
            crate::core::schemes::parse_color(value)
        });
        Self {
            id,
            layout: PaneLayout::leaf(pane_id),
            panes: vec![pane],
            active_pane: pane_id,
            user_title: None,
            color,
            pinned: false,
            has_activity: false,
            ever_active: true,
            broadcast: false,
            maximized: None,
            last_focus: Instant::now(),
            created: Instant::now(),
        }
    }

    pub fn from_panes(id: u64, panes: Vec<Pane>, layout: PaneLayout) -> Self {
        let active_pane = layout.leaves().first().copied().unwrap_or(1);
        Self {
            id,
            layout,
            panes,
            active_pane,
            user_title: None,
            color: None,
            pinned: false,
            has_activity: false,
            ever_active: true,
            broadcast: false,
            maximized: None,
            last_focus: Instant::now(),
            created: Instant::now(),
        }
    }

    pub fn pane(&self, id: u64) -> Option<&Pane> {
        self.panes.iter().find(|pane| pane.id == id)
    }

    pub fn pane_mut(&mut self, id: u64) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|pane| pane.id == id)
    }

    pub fn active(&self) -> Option<&Pane> {
        self.pane(self.active_pane)
    }

    pub fn active_mut(&mut self) -> Option<&mut Pane> {
        self.pane_mut(self.active_pane)
    }

    pub fn title(&self, config: &Config) -> String {
        if let Some(title) = &self.user_title {
            return title.clone();
        }
        self.active()
            .map(|pane| pane.title(config))
            .unwrap_or_else(|| "TabiR".into())
    }

    pub fn icon(&self) -> &str {
        self.active().map(|pane| pane.profile.icon()).unwrap_or("terminal")
    }

    pub fn profile_id(&self) -> Option<String> {
        self.active().map(|pane| pane.profile.id.clone())
    }

    pub fn poll(&mut self) -> Vec<(u64, PaneEvent)> {
        let mut events = Vec::new();
        for pane in &mut self.panes {
            for event in pane.poll() {
                events.push((pane.id, event));
            }
        }
        events
    }

    pub fn split(
        &mut self,
        target: u64,
        axis: SplitAxis,
        new_first: bool,
        id: u64,
        profile: Profile,
        config: &Config,
        inherited_cwd: Option<&std::path::Path>,
    ) -> Option<u64> {
        let columns = self.pane(target)?.screen.columns() as u16;
        let rows = self.pane(target)?.screen.rows() as u16;
        // Give the new session the grid it will get after the split is laid
        // out. Starting a full-screen program at the parent's full size makes
        // it resize immediately and can leave its initial cursor misplaced.
        let (columns, rows) = match axis {
            SplitAxis::Horizontal => ((columns.saturating_sub(2) / 2).max(2), rows),
            SplitAxis::Vertical => (columns, (rows.saturating_sub(2) / 2).max(1)),
        };
        let pane = Pane::new(id, profile, config, columns, rows, inherited_cwd);
        self.panes.push(pane);
        if self.layout.split(target, id, id, axis, new_first) {
            Some(id)
        } else {
            self.panes.retain(|pane| pane.id != id);
            None
        }
    }

    pub fn close_pane(&mut self, pane: u64) -> bool {
        if self.panes.len() <= 1 {
            return false;
        }
        if !self.layout.remove(pane) {
            return false;
        }
        self.panes.retain(|candidate| candidate.id != pane);
        if self.maximized == Some(pane) {
            self.maximized = None;
        }
        if self.active_pane == pane {
            if let Some(next) = self.layout.leaves().first().copied() {
                self.active_pane = next;
            }
        }
        true
    }

    pub fn duplicate_profile(&self) -> Option<Profile> {
        self.active().map(|pane| pane.profile.clone())
    }

    pub fn set_palette(&mut self, config: &Config) {
        for pane in &mut self.panes {
            pane.set_palette(config);
        }
    }

    pub fn has_open_sessions(&self) -> bool {
        self.panes.iter().any(Pane::is_open)
    }

    pub fn needs_attention(&self) -> bool {
        self.has_activity || self.panes.iter().any(|pane| pane.bell_flashing())
    }
}

/// Recreate a tab (for duplicate/restart) by opening every pane's profile and
/// rebuilding the same layout tree.
pub fn clone_layout(layout: &PaneLayout, mapping: &std::collections::HashMap<u64, u64>) -> PaneLayout {
    match layout {
        PaneLayout::Leaf { pane } => PaneLayout::Leaf { pane: mapping.get(pane).copied().unwrap_or(*pane) },
        PaneLayout::Split { id, axis, ratio, first, second } => PaneLayout::Split {
            id: *id,
            axis: *axis,
            ratio: *ratio,
            first: Box::new(clone_layout(first, mapping)),
            second: Box::new(clone_layout(second, mapping)),
        },
    }
}

/// Cheap UTF-8 lead-byte classification for the deferred font tiers.
///
/// Three-byte sequences in this range cover CJK, kana, and Hangul. Four-byte
/// sequences starting `F0 A0..AF` are CJK extensions; other `F0` sequences are
/// usually supplementary-plane emoji. Split sequences are refined by the
/// visible-cell classifier, so a missed tier is picked up on the next frame.
fn output_wide_fonts(data: &[u8]) -> WideFonts {
    let mut result = WideFonts::None;
    for (index, byte) in data.iter().enumerate() {
        let found = match *byte {
            0xE3..=0xED => WideFonts::Cjk,
            0xF0 => match data.get(index + 1) {
                Some(next) if (0xA0..=0xAF).contains(next) => WideFonts::Cjk,
                _ => WideFonts::Emoji,
            },
            _ => continue,
        };
        result = result.union(found);
        if result == WideFonts::All {
            break;
        }
    }
    result
}

pub fn behavior_on_session_end(profile: &Profile) -> &str {
    profile.behavior_on_session_end.as_deref().unwrap_or("auto")
}

/// Whether a pane can inherit a working directory when splitting.
pub fn local_profile_with_cwd(profile: &Profile, config: &Config, cwd: Option<&std::path::Path>) -> Profile {
    let mut profile = profile.clone();
    profile.id = format!("{}:split:{}", profile.kind, crate::core::util::random_id());
    profile.is_builtin = false;
    if let TypedOptions::Local(mut options) = profile.typed_options(config) {
        if options.cwd.is_none() {
            if let Some(cwd) = cwd {
                options.cwd = Some(cwd.to_string_lossy().into_owned());
            }
        }
        profile.options = serde_yaml::to_value(&options).unwrap_or(profile.options);
    }
    profile
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_splits_and_removes() {
        let mut layout = PaneLayout::leaf(1);
        assert!(layout.split(1, 2, 10, SplitAxis::Horizontal, false));
        assert_eq!(layout.leaves(), vec![1, 2]);
        assert!(layout.split(2, 3, 11, SplitAxis::Vertical, true));
        assert_eq!(layout.leaves(), vec![1, 3, 2]);
        assert!(layout.remove(3));
        assert_eq!(layout.leaves(), vec![1, 2]);
        assert!(layout.remove(2));
        assert_eq!(layout.leaves(), vec![1]);
        assert!(!layout.remove(1));
    }

    #[test]
    fn output_wide_font_detection_splits_cjk_and_emoji() {
        assert_eq!(output_wide_fonts(b"plain ASCII"), WideFonts::None);
        assert_eq!(output_wide_fonts("\u{2500}\u{2192}".as_bytes()), WideFonts::None);
        assert_eq!(output_wide_fonts("\u{e0b0}".as_bytes()), WideFonts::None);
        assert_eq!(output_wide_fonts("中".as_bytes()), WideFonts::Cjk);
        assert_eq!(output_wide_fonts("あ".as_bytes()), WideFonts::Cjk);
        assert_eq!(output_wide_fonts("한".as_bytes()), WideFonts::Cjk);
        assert_eq!(output_wide_fonts("😀".as_bytes()), WideFonts::Emoji);
        assert_eq!(output_wide_fonts("中😀".as_bytes()), WideFonts::All);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn first_pane_title_is_not_activity() {
        let config = Config::default();
        let mut profile = Profile::new("local", "Test");
        profile.options = serde_yaml::from_str("command: /bin/sh\n").unwrap();
        let mut pane = Pane::new(1, profile, &config, 80, 24, None);

        let mut events = Vec::new();
        for event in pane.screen.feed(b"\x1b]0;first\x07") {
            pane.handle_screen_event(event, &mut events);
        }
        assert!(matches!(
            events.last(),
            Some(PaneEvent::TitleChanged { initial: true })
        ));

        let mut events = Vec::new();
        for event in pane.screen.feed(b"\x1b]0;second\x07") {
            pane.handle_screen_event(event, &mut events);
        }
        assert!(matches!(
            events.last(),
            Some(PaneEvent::TitleChanged { initial: false })
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pane_reports_shell_process_cwd_without_osc7() {
        let config = Config::default();
        let mut profile = Profile::new("local", "sh");
        profile.options = serde_yaml::from_str("command: /bin/sh\n").unwrap();
        let pane = Pane::new(1, profile, &config, 80, 24, None);
        assert_eq!(
            pane.current_cwd(),
            Some(crate::core::util::home_dir())
        );
    }

    #[test]
    fn powershell_core_titles_use_pwsh() {
        assert_eq!(
            normalize_shell_title(r"C:\Program Files\PowerShell\7\pwsh.exe"),
            "PWSH"
        );
        assert_eq!(normalize_shell_title("/usr/bin/pwsh"), "PWSH");
        assert_eq!(normalize_shell_title("\"pwsh.exe\""), "PWSH");
        assert_eq!(
            normalize_shell_title(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
        );
    }

    #[test]
    fn adjusts_ratios_within_bounds() {
        let mut layout = PaneLayout::leaf(1);
        layout.split(1, 2, 10, SplitAxis::Horizontal, false);
        assert!(layout.adjust_ratio(1, 10.0, SplitAxis::Horizontal));
        match layout {
            PaneLayout::Split { ratio, .. } => assert!((ratio - 0.92).abs() < 0.001),
            _ => panic!("not split"),
        }
    }
}