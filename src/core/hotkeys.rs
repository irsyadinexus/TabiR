//! Hotkey parsing and matching.
//!
//! Tabby accepts both `Ctrl-Shift-W` and `Ctrl+Shift+W` style specs.

use egui::{Key, Modifiers};

use super::config::Hotkeys;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    pub key: Key,
    pub key_name: String,
}

impl Hotkey {
    pub fn parse(spec: &str) -> Option<Self> {
        let spec = spec.trim();
        if spec.is_empty() {
            return None;
        }
        let separator = if spec.contains('+') { "+" } else { "-" };
        let mut parts: Vec<&str> = spec.split(separator).collect();

        // Handle a literal separator as the key: `Ctrl--`, `Ctrl-+`, `Ctrl++`.
        let mut key = parts.pop().unwrap_or("");
        while key.is_empty() && !parts.is_empty() {
            key = separator;
            parts.pop();
        }
        if key.is_empty() {
            return None;
        }

        let mut ctrl = false;
        let mut shift = false;
        let mut alt = false;
        let mut meta = false;
        for part in parts {
            match part.trim().to_ascii_lowercase().as_str() {
                "" => {}
                "ctrl" | "control" => ctrl = true,
                "shift" => shift = true,
                "alt" | "option" | "opt" | "⌥" => alt = true,
                "meta" | "cmd" | "command" | "⌘" | "win" | "super" => meta = true,
                other => {
                    log::warn!("Unknown modifier {other:?} in hotkey {spec:?}");
                    return None;
                }
            }
        }

        let key = Key::from_name(key)?;
        Some(Self {
            ctrl,
            shift,
            alt,
            meta,
            key,
            key_name: key.name().to_string(),
        })
    }

    pub fn matches(&self, modifiers: &Modifiers, key: Key) -> bool {
        self.key == key
            && self.ctrl == modifiers.ctrl
            && self.shift == modifiers.shift
            && self.alt == modifiers.alt
            && self.meta == modifiers.mac_cmd
    }

    pub fn display(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.meta {
            parts.push(if cfg!(target_os = "macos") { "Cmd" } else { "Win" }.to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        parts.push(self.key_name.clone());
        parts.join("-")
    }
}

#[derive(Clone, Debug, Default)]
pub struct HotkeyRegistry {
    bindings: Vec<(String, Hotkey)>,
}

impl HotkeyRegistry {
    pub fn from_config(config: &Hotkeys) -> Self {
        let mut bindings = Vec::new();
        for (id, value) in &config.bindings {
            for stroke in value.strokes() {
                match Hotkey::parse(&stroke) {
                    Some(hotkey) => bindings.push((id.clone(), hotkey)),
                    None => log::debug!("Ignoring hotkey {id}={stroke:?}"),
                }
            }
        }
        Self { bindings }
    }

    /// Find the hotkey action matching a keyboard event.
    pub fn find(&self, modifiers: &Modifiers, key: Key) -> Option<&str> {
        self.bindings
            .iter()
            .find(|(_, hotkey)| hotkey.matches(modifiers, key))
            .map(|(id, _)| id.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }
}

/// IDs for every action implemented by the GUI. Used by the hotkey editor.
pub const KNOWN_ACTIONS: &[(&str, &str)] = &[
    ("new-tab", "New tab"),
    ("close-tab", "Close tab"),
    ("reopen-tab", "Reopen last tab"),
    ("next-tab", "Next tab"),
    ("previous-tab", "Previous tab"),
    ("move-tab-left", "Move tab left"),
    ("move-tab-right", "Move tab right"),
    ("duplicate-tab", "Duplicate tab"),
    ("pin-tab", "Pin or unpin tab"),
    ("rename-tab", "Rename tab"),
    ("restart-tab", "Restart tab"),
    ("explode-tab", "Explode panes into tabs"),
    ("combine-tabs", "Combine tabs"),
    ("toggle-fullscreen", "Toggle fullscreen"),
    ("command-selector", "Show command selector"),
    ("profile-selector", "Show profile selector"),
    ("switch-profile", "Switch profile"),
    ("toggle-last-tab", "Toggle last tab"),
    ("copy", "Copy to clipboard"),
    ("paste", "Paste from clipboard"),
    ("select-all", "Select all"),
    ("clear", "Clear terminal"),
    ("search", "Search"),
    ("zoom-in", "Zoom in"),
    ("zoom-out", "Zoom out"),
    ("reset-zoom", "Reset zoom"),
    ("copy-current-path", "Copy current path"),
    ("ctrl-c", "Intelligent Ctrl-C"),
    ("home", "Beginning of the line"),
    ("end", "End of the line"),
    ("previous-word", "Jump to previous word"),
    ("next-word", "Jump to next word"),
    ("delete-previous-word", "Delete previous word"),
    ("delete-line", "Delete entire line"),
    ("delete-next-word", "Delete next word"),
    ("insert-new-line", "Insert new line"),
    ("pane-focus-all", "Broadcast to all panes"),
    ("focus-all-tabs", "Broadcast to all tabs"),
    ("scroll-to-top", "Scroll to top"),
    ("scroll-page-up", "Scroll one page up"),
    ("scroll-up", "Scroll one line up"),
    ("scroll-down", "Scroll one line down"),
    ("scroll-page-down", "Scroll one page down"),
    ("scroll-to-bottom", "Scroll to bottom"),
    ("split-right", "Split right"),
    ("split-left", "Split left"),
    ("split-bottom", "Split down"),
    ("split-top", "Split up"),
    ("close-pane", "Close pane"),
    ("pane-maximize", "Maximize pane"),
    ("pane-nav-left", "Focus pane left"),
    ("pane-nav-right", "Focus pane right"),
    ("pane-nav-up", "Focus pane up"),
    ("pane-nav-down", "Focus pane down"),
    ("pane-nav-next", "Focus next pane"),
    ("pane-nav-previous", "Focus previous pane"),
    ("pane-nav-1", "Focus pane 1"),
    ("pane-nav-2", "Focus pane 2"),
    ("pane-nav-3", "Focus pane 3"),
    ("pane-nav-4", "Focus pane 4"),
    ("pane-nav-5", "Focus pane 5"),
    ("pane-nav-6", "Focus pane 6"),
    ("pane-nav-7", "Focus pane 7"),
    ("pane-nav-8", "Focus pane 8"),
    ("pane-nav-9", "Focus pane 9"),
    ("pane-increase-vertical", "Increase pane height"),
    ("pane-decrease-vertical", "Decrease pane height"),
    ("pane-increase-horizontal", "Increase pane width"),
    ("pane-decrease-horizontal", "Decrease pane width"),
    ("reconnect-tab", "Reconnect tab"),
    ("disconnect-tab", "Disconnect tab"),
    ("restart-ssh-session", "Restart SSH session"),
    ("restart-serial-session", "Restart serial session"),
    ("restart-telnet-session", "Restart telnet session"),
    ("serial", "Open serial"),
    ("open-sftp", "Open SFTP"),
    ("tab-1", "Go to tab 1"),
    ("tab-2", "Go to tab 2"),
    ("tab-3", "Go to tab 3"),
    ("tab-4", "Go to tab 4"),
    ("tab-5", "Go to tab 5"),
    ("tab-6", "Go to tab 6"),
    ("tab-7", "Go to tab 7"),
    ("tab-8", "Go to tab 8"),
    ("tab-9", "Go to tab 9"),
    ("tab-10", "Go to tab 10"),
    ("tab-11", "Go to tab 11"),
    ("tab-12", "Go to tab 12"),
    ("tab-13", "Go to tab 13"),
    ("tab-14", "Go to tab 14"),
    ("tab-15", "Go to tab 15"),
    ("tab-16", "Go to tab 16"),
    ("tab-17", "Go to tab 17"),
    ("tab-18", "Go to tab 18"),
    ("tab-19", "Go to tab 19"),
    ("tab-20", "Go to tab 20"),
    ("debug-save-state", "Save terminal state (debug)"),
    ("debug-load-state", "Load terminal state (debug)"),
    ("debug-copy-state", "Copy terminal state (debug)"),
    ("debug-paste-state", "Paste terminal state (debug)"),
    ("debug-save-output", "Save session output (debug)"),
    ("debug-load-output", "Load terminal output (debug)"),
    ("debug-copy-output", "Copy session output (debug)"),
    ("debug-paste-output", "Paste session output (debug)"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_specs() {
        let hotkey = Hotkey::parse("Ctrl-Shift-W").unwrap();
        assert!(hotkey.ctrl && hotkey.shift && !hotkey.alt);
        assert_eq!(hotkey.key, Key::W);

        let plus = Hotkey::parse("Ctrl-Shift-+").unwrap();
        assert_eq!(plus.key, Key::Plus);

        let minus = Hotkey::parse("Ctrl--").unwrap();
        assert!(minus.ctrl);
        assert_eq!(minus.key, Key::Minus);

        let func = Hotkey::parse("F11").unwrap();
        assert_eq!(func.key, Key::F11);

        let enter = Hotkey::parse("Alt-Enter").unwrap();
        assert_eq!(enter.key, Key::Enter);

        let insert = Hotkey::parse("Shift-Insert").unwrap();
        assert_eq!(insert.key, Key::Insert);
        assert!(insert.shift);
    }

    #[test]
    fn parses_plus_separator() {
        let hotkey = Hotkey::parse("Ctrl+Alt+T").unwrap();
        assert!(hotkey.ctrl && hotkey.alt);
        assert_eq!(hotkey.key, Key::T);
    }

    #[test]
    fn matches_modifiers_exactly() {
        let hotkey = Hotkey::parse("Ctrl-Shift-W").unwrap();
        assert!(hotkey.matches(
            &Modifiers { ctrl: true, shift: true, ..Default::default() },
            Key::W
        ));
        assert!(!hotkey.matches(
            &Modifiers { ctrl: true, shift: false, ..Default::default() },
            Key::W
        ));
        assert!(!hotkey.matches(
            &Modifiers { ctrl: true, shift: true, ..Default::default() },
            Key::Q
        ));
    }

    #[test]
    fn builds_registry_from_config() {
        let mut config = Hotkeys::default();
        config.set("close-tab", vec!["Ctrl-Shift-W".into()]);
        let registry = HotkeyRegistry::from_config(&config);
        assert_eq!(
            registry.find(
                &Modifiers { ctrl: true, shift: true, ..Default::default() },
                Key::W
            ),
            Some("close-tab")
        );
    }
}