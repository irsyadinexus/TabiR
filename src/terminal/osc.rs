//! A small OSC observer.
//!
//! The terminal emulator itself handles titles and OSC 52; this scanner extracts
//! the pieces Tabby implements on top of it: working directory reports,
//! desktop notifications, progress and shell-integration marks.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::core::util::cwd_from_osc7;

pub const MAX_OSC_LENGTH: usize = 8 * 1024 * 1024;
const MAX_PENDING_NOTIFICATIONS: usize = 16;
const MAX_NOTIFICATION_FIELD: usize = 8 * 1024;
const MAX_NOTIFICATION_ID: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub title: Option<String>,
    pub body: String,
    pub id: Option<String>,
    pub occasion: Occasion,
    pub focus_on_click: bool,
    pub report_click: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occasion {
    Unfocused,
    Invisible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressKind {
    Normal,
    Error,
    Indeterminate,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub kind: ProgressKind,
    pub value: Option<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OscEvent {
    Cwd(PathBuf),
    Clipboard(String),
    Notification(Notification),
    CloseNotification(String),
    Progress(Option<Progress>),
    /// OSC 133 shell integration: A = prompt start, B = prompt end,
    /// C = command start, D = command finished.
    PromptMark(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    Osc,
}

pub struct OscScanner {
    state: State,
    buffer: Vec<u8>,
    overflow: bool,
    saw_escape: bool,
    pending_notifications: HashMap<String, Notification>,
    last_progress: u8,
}

impl Default for OscScanner {
    fn default() -> Self {
        Self {
            state: State::Ground,
            buffer: Vec::new(),
            overflow: false,
            saw_escape: false,
            pending_notifications: HashMap::new(),
            last_progress: 0,
        }
    }
}

impl OscScanner {
    pub fn scan(&mut self, data: &[u8]) -> Vec<OscEvent> {
        let mut events = Vec::new();
        for &byte in data {
            match self.state {
                State::Ground => {
                    if byte == 0x1b {
                        self.state = State::Escape;
                    }
                }
                State::Escape => {
                    if byte == b']' {
                        self.state = State::Osc;
                        self.buffer.clear();
                        self.overflow = false;
                        self.saw_escape = false;
                    } else if byte != 0x1b {
                        self.state = State::Ground;
                    }
                }
                State::Osc => {
                    if self.saw_escape {
                        self.saw_escape = false;
                        if byte == b'\\' {
                            self.finish(&mut events);
                            self.state = State::Ground;
                            continue;
                        }
                        self.push(0x1b);
                        if byte == 0x18 || byte == 0x1a {
                            self.buffer.clear();
                            self.state = State::Ground;
                            continue;
                        }
                    }
                    if byte == 0x07 {
                        self.finish(&mut events);
                        self.state = State::Ground;
                    } else if byte == 0x1b {
                        self.saw_escape = true;
                    } else if byte == 0x18 || byte == 0x1a {
                        self.buffer.clear();
                        self.state = State::Ground;
                    } else {
                        self.push(byte);
                    }
                }
            }
        }
        events
    }

    fn push(&mut self, byte: u8) {
        if self.buffer.len() < MAX_OSC_LENGTH {
            self.buffer.push(byte);
        } else {
            self.overflow = true;
        }
    }

    fn finish(&mut self, events: &mut Vec<OscEvent>) {
        if self.saw_escape {
            self.saw_escape = false;
        }
        if self.overflow {
            self.buffer.clear();
            self.overflow = false;
            return;
        }
        let payload = std::mem::take(&mut self.buffer);
        let payload = String::from_utf8_lossy(&payload);
        self.handle(&payload, events);
    }

    fn handle(&mut self, payload: &str, events: &mut Vec<OscEvent>) {
        let (code_part, rest) = payload.split_once(';').unwrap_or((payload, ""));
        let code: u32 = match code_part.parse() {
            Ok(code) => code,
            Err(_) => return,
        };
        match code {
            7 => {
                if let Some(path) = cwd_from_osc7(rest) {
                    events.push(OscEvent::Cwd(path));
                }
            }
            9 => self.handle_osc9(rest, events),
            52 => {
                // The emulator itself applies OSC 52; expose copies for the
                // application clipboard as well.
                let (selection, data) = rest.split_once(';').unwrap_or((rest, ""));
                if (selection == "c" || selection.is_empty()) && data != "?" {
                    use base64::Engine;
                    if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(data) {
                        if let Ok(text) = String::from_utf8(decoded) {
                            events.push(OscEvent::Clipboard(text));
                        }
                    }
                }
            }
            99 => {
                let (meta, text) = rest.split_once(';').unwrap_or((rest, ""));
                self.handle_kitty(meta, text, events);
            }
            133 => {
                if let Some(kind) = rest.chars().next() {
                    if matches!(kind, 'A' | 'B' | 'C' | 'D') {
                        events.push(OscEvent::PromptMark(kind));
                    }
                }
            }
            777 => {
                let mut parts = rest.splitn(3, ';');
                let kind = parts.next().unwrap_or("");
                let title = parts.next().unwrap_or("");
                let body = parts.next().unwrap_or("");
                if kind == "notify" {
                    events.push(OscEvent::Notification(Notification {
                        title: (!title.is_empty()).then(|| title.to_string()),
                        body: body.to_string(),
                        id: None,
                        occasion: Occasion::Unfocused,
                        focus_on_click: true,
                        report_click: false,
                    }));
                }
            }
            1337 => {
                if let Some(dir) = rest.strip_prefix("CurrentDir=") {
                    let dir = if let Some(rest) = dir.strip_prefix('~') {
                        format!("{}{}", crate::core::util::home_dir().display(), rest)
                    } else {
                        dir.to_string()
                    };
                    events.push(OscEvent::Cwd(PathBuf::from(dir)));
                }
            }
            _ => {}
        }
    }

    fn handle_osc9(&mut self, rest: &str, events: &mut Vec<OscEvent>) {
        let (first, remainder) = rest.split_once(';').unwrap_or((rest, ""));
        let subcommand: Option<u32> = first.parse().ok();
        if let Some(subcommand) = subcommand {
            if (1..=12).contains(&subcommand) {
                if subcommand == 4 {
                    let mut params = remainder.splitn(2, ';');
                    self.handle_progress(
                        params.next().unwrap_or(""),
                        params.next().unwrap_or(""),
                        events,
                    );
                }
                return;
            }
        }
        if !rest.is_empty() {
            events.push(OscEvent::Notification(Notification {
                title: None,
                body: rest.to_string(),
                id: None,
                occasion: Occasion::Unfocused,
                focus_on_click: true,
                report_click: false,
            }));
        }
    }

    fn handle_progress(&mut self, state: &str, value: &str, events: &mut Vec<OscEvent>) {
        let state: u32 = match state.parse() {
            Ok(state) => state,
            Err(_) => return,
        };
        let parsed: Option<i32> = value.parse().ok();
        let value = parsed.map(|v| v.clamp(0, 100));
        match state {
            0 => {
                self.last_progress = 0;
                events.push(OscEvent::Progress(None));
            }
            3 => events.push(OscEvent::Progress(Some(Progress {
                kind: ProgressKind::Indeterminate,
                value: None,
            }))),
            1 | 2 | 4 => {
                let v = match value {
                    Some(v) => v as u8,
                    None => {
                        if state == 1 {
                            0
                        } else {
                            self.last_progress
                        }
                    }
                };
                self.last_progress = v;
                events.push(OscEvent::Progress(Some(Progress {
                    kind: match state {
                        1 => ProgressKind::Normal,
                        2 => ProgressKind::Error,
                        _ => ProgressKind::Paused,
                    },
                    value: Some(v),
                })));
            }
            _ => {}
        }
    }

    fn handle_kitty(&mut self, metadata: &str, payload: &str, events: &mut Vec<OscEvent>) {
        let mut options = HashMap::new();
        for pair in metadata.split(':') {
            if let Some((key, value)) = pair.split_once('=') {
                if !key.is_empty() {
                    options.insert(key, value);
                }
            }
        }
        let id: String = options
            .get("i")
            .copied()
            .unwrap_or("")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "_-+.".contains(*c))
            .take(MAX_NOTIFICATION_ID)
            .collect();
        let payload_type = options.get("p").copied().unwrap_or("title");

        if payload_type == "?" {
            // Response to a capability query is the caller's job; nothing to show.
            return;
        }
        if payload_type == "close" {
            if !id.is_empty() {
                self.pending_notifications.remove(&id);
                events.push(OscEvent::CloseNotification(id));
            }
            return;
        }
        if payload_type != "title" && payload_type != "body" {
            return;
        }
        let mut payload = payload.to_string();
        if options.get("e") == Some(&"1") {
            use base64::Engine;
            if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&payload) {
                payload = String::from_utf8_lossy(&decoded).into_owned();
            }
        }

        let mut notification = self.pending_notifications.remove(&id).unwrap_or(Notification {
            title: None,
            body: String::new(),
            id: (!id.is_empty()).then(|| id.clone()),
            occasion: Occasion::Unfocused,
            focus_on_click: true,
            report_click: false,
        });
        let field = if payload_type == "title" { "title" } else { "body" };
        if field == "title" {
            let joined = format!("{}{}", notification.title.clone().unwrap_or_default(), payload);
            notification.title = Some(joined.chars().take(MAX_NOTIFICATION_FIELD).collect());
        } else {
            notification.body = format!("{}{}", notification.body, payload)
                .chars()
                .take(MAX_NOTIFICATION_FIELD)
                .collect();
        }

        if let Some(occasion) = options.get("o") {
            notification.occasion = if *occasion == "invisible" {
                Occasion::Invisible
            } else {
                Occasion::Unfocused
            };
        }
        if let Some(actions) = options.get("a") {
            for action in actions.split(',') {
                let enable = !action.starts_with('-');
                let name = action.trim_start_matches('-');
                if name == "focus" {
                    notification.focus_on_click = enable;
                } else if name == "report" {
                    notification.report_click = enable;
                }
            }
        }

        if options.get("d") == Some(&"0") {
            if self.pending_notifications.len() >= MAX_PENDING_NOTIFICATIONS {
                if let Some(key) = self.pending_notifications.keys().next().cloned() {
                    self.pending_notifications.remove(&key);
                }
            }
            self.pending_notifications.insert(id, notification);
            return;
        }

        if notification.title.is_none() && notification.body.is_empty() {
            return;
        }
        if notification.body.is_empty() {
            notification.body = notification.title.take().unwrap_or_default();
        }
        events.push(OscEvent::Notification(notification));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan_all(scanner: &mut OscScanner, data: &[u8]) -> Vec<OscEvent> {
        scanner.scan(data)
    }

    #[test]
    fn scans_cwd_reports() {
        let mut scanner = OscScanner::default();
        let events = scan_all(&mut scanner, b"\x1b]7;file://localhost/tmp\x07");
        match &events[0] {
            OscEvent::Cwd(path) => assert_eq!(path, &PathBuf::from("/tmp")),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn scans_split_sequences() {
        let mut scanner = OscScanner::default();
        assert!(scanner.scan(b"\x1b]7;file:///").is_empty());
        let events = scanner.scan(b"tmp\x1b\\");
        assert_eq!(events, vec![OscEvent::Cwd(PathBuf::from("/tmp"))]);
    }

    #[test]
    fn parses_notifications() {
        let mut scanner = OscScanner::default();
        let events = scanner.scan(b"\x1b]777;notify;Title;Body\x07");
        match &events[0] {
            OscEvent::Notification(notification) => {
                assert_eq!(notification.title.as_deref(), Some("Title"));
                assert_eq!(notification.body, "Body");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_progress() {
        let mut scanner = OscScanner::default();
        let events = scanner.scan(b"\x1b]9;4;1;42\x07");
        assert_eq!(
            events,
            vec![OscEvent::Progress(Some(Progress {
                kind: ProgressKind::Normal,
                value: Some(42)
            }))]
        );
        let events = scanner.scan(b"\x1b]9;4;0;0\x07");
        assert_eq!(events, vec![OscEvent::Progress(None)]);
    }

    #[test]
    fn parses_kitty_notifications() {
        let mut scanner = OscScanner::default();
        let events = scanner.scan(b"\x1b]99;i=abc:d=0:p=title;Hello\x07");
        assert!(events.is_empty());
        let events = scanner.scan(b"\x1b]99;i=abc:p=body;World\x07");
        match &events[0] {
            OscEvent::Notification(notification) => {
                assert_eq!(notification.id.as_deref(), Some("abc"));
                assert_eq!(notification.title.as_deref(), Some("Hello"));
                assert_eq!(notification.body, "World");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_prompt_marks() {
        let mut scanner = OscScanner::default();
        let events = scanner.scan(b"\x1b]133;A\x07");
        assert_eq!(events, vec![OscEvent::PromptMark('A')]);
    }
}