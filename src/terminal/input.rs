//! Keyboard, mouse and paste encoding for the terminal.

use alacritty_terminal::term::TermMode;
use egui::{Event, Key, Modifiers};

/// Normalize pasted line endings to CR, like xterm.js.
pub fn normalize_paste_line_endings(data: &str) -> String {
    data.replace("\r\n", "\r").replace('\n', "\r")
}

pub fn normalize_paste(
    data: &str,
    replace_newlines_with_spaces: bool,
    trim_whitespace: bool,
) -> String {
    let mut data = normalize_paste_line_endings(data);
    if replace_newlines_with_spaces {
        data = data.replace('\r', " ");
    }
    if trim_whitespace {
        while data.ends_with(['\r', '\n', ' ']) {
            data.pop();
        }
        while data.starts_with(['\r', '\n', ' ']) {
            data.remove(0);
        }
    }
    data
}

/// Wrap a paste in bracketed paste markers when the application asked for it.
pub fn encode_paste(data: &str, mode: TermMode, bracketed_paste: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(data.len() + 16);
    if bracketed_paste && mode.contains(TermMode::BRACKETED_PASTE) {
        bytes.extend_from_slice(b"\x1b[200~");
        bytes.extend_from_slice(data.as_bytes());
        bytes.extend_from_slice(b"\x1b[201~");
    } else {
        bytes.extend_from_slice(data.as_bytes());
    }
    bytes
}

fn modifier_code(modifiers: &Modifiers) -> u8 {
    1 + u8::from(modifiers.shift)
        + 2 * u8::from(modifiers.alt)
        + 4 * u8::from(modifiers.ctrl)
        + 8 * u8::from(modifiers.mac_cmd)
}

fn csi(final_byte: char) -> Vec<u8> {
    format!("\x1b[{final_byte}").into_bytes()
}

fn ss3(final_byte: char) -> Vec<u8> {
    format!("\x1bO{final_byte}").into_bytes()
}

fn csi_modified(final_byte: char, modifiers: &Modifiers) -> Vec<u8> {
    let code = modifier_code(modifiers);
    if code <= 1 {
        csi(final_byte)
    } else {
        format!("\x1b[1;{code}{final_byte}").into_bytes()
    }
}

fn tilde(code: u32, modifiers: &Modifiers) -> Vec<u8> {
    let mod_code = modifier_code(modifiers);
    if mod_code <= 1 {
        format!("\x1b[{code}~").into_bytes()
    } else {
        format!("\x1b[{code};{mod_code}~").into_bytes()
    }
}

/// Map a printable key to its character for control/alt handling.
fn key_char(key: Key, shift: bool) -> Option<char> {
    if let Some(ch) = key.name().chars().next() {
        if ch.is_ascii_alphabetic() {
            return Some(if shift { ch.to_ascii_uppercase() } else { ch.to_ascii_lowercase() });
        }
    }
    let ch = match key {
        Key::Num0 => '0',
        Key::Num1 => '1',
        Key::Num2 => '2',
        Key::Num3 => '3',
        Key::Num4 => '4',
        Key::Num5 => '5',
        Key::Num6 => '6',
        Key::Num7 => '7',
        Key::Num8 => '8',
        Key::Num9 => '9',
        Key::Space => ' ',
        Key::Minus => '-',
        Key::Equals => '=',
        Key::Comma => ',',
        Key::Period => '.',
        Key::Slash => '/',
        Key::Backslash => '\\',
        Key::Semicolon => ';',
        Key::Quote => '\'',
        Key::Backtick => '`',
        Key::OpenBracket => '[',
        Key::CloseBracket => ']',
        _ => return None,
    };
    Some(if shift {
        match ch {
            '1' => '!',
            '2' => '@',
            '3' => '#',
            '4' => '$',
            '5' => '%',
            '6' => '^',
            '7' => '&',
            '8' => '*',
            '9' => '(',
            '0' => ')',
            ' ' => ' ',
            '-' => '_',
            '=' => '+',
            ',' => '<',
            '.' => '>',
            '/' => '?',
            '\\' => '|',
            ';' => ':',
            '\'' => '"',
            '`' => '~',
            '[' => '{',
            ']' => '}',
            other => other,
        }
    } else {
        ch
    })
}

fn control_code(ch: char) -> Option<u8> {
    match ch {
        'a'..='z' => Some(ch as u8 - b'a' + 1),
        'A'..='Z' => Some(ch as u8 - b'A' + 1),
        '@' | ' ' => Some(0),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' => Some(0x1f),
        '?' => Some(0x7f),
        _ => None,
    }
}

/// Encode a key press. Returns `None` for keys the terminal does not consume.
pub fn encode_key(
    key: Key,
    modifiers: &Modifiers,
    mode: TermMode,
    alt_is_meta: bool,
) -> Option<Vec<u8>> {
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    match key {
        Key::Enter => {
            let mut bytes = Vec::new();
            if modifiers.alt {
                bytes.push(0x1b);
            }
            bytes.push(b'\r');
            Some(bytes)
        }
        Key::Tab => {
            if modifiers.shift {
                Some(b"\x1b[Z".to_vec())
            } else {
                Some(vec![b'\t'])
            }
        }
        Key::Backspace => {
            let byte = if modifiers.ctrl { 0x08 } else { 0x7f };
            let mut bytes = Vec::new();
            if modifiers.alt {
                bytes.push(0x1b);
            }
            bytes.push(byte);
            Some(bytes)
        }
        Key::Escape => Some(vec![0x1b]),
        Key::Insert => Some(tilde(2, modifiers)),
        Key::Delete => Some(tilde(3, modifiers)),
        Key::PageUp => Some(tilde(5, modifiers)),
        Key::PageDown => Some(tilde(6, modifiers)),
        Key::Home => {
            if app_cursor && modifier_code(modifiers) <= 1 {
                Some(ss3('H'))
            } else {
                Some(csi_modified('H', modifiers))
            }
        }
        Key::End => {
            if app_cursor && modifier_code(modifiers) <= 1 {
                Some(ss3('F'))
            } else {
                Some(csi_modified('F', modifiers))
            }
        }
        Key::ArrowUp => Some(if app_cursor && modifier_code(modifiers) <= 1 {
            ss3('A')
        } else {
            csi_modified('A', modifiers)
        }),
        Key::ArrowDown => Some(if app_cursor && modifier_code(modifiers) <= 1 {
            ss3('B')
        } else {
            csi_modified('B', modifiers)
        }),
        Key::ArrowRight => Some(if app_cursor && modifier_code(modifiers) <= 1 {
            ss3('C')
        } else {
            csi_modified('C', modifiers)
        }),
        Key::ArrowLeft => Some(if app_cursor && modifier_code(modifiers) <= 1 {
            ss3('D')
        } else {
            csi_modified('D', modifiers)
        }),
        Key::F1 => Some(function_key(1, modifiers)),
        Key::F2 => Some(function_key(2, modifiers)),
        Key::F3 => Some(function_key(3, modifiers)),
        Key::F4 => Some(function_key(4, modifiers)),
        Key::F5 => Some(tilde(15, modifiers)),
        Key::F6 => Some(tilde(17, modifiers)),
        Key::F7 => Some(tilde(18, modifiers)),
        Key::F8 => Some(tilde(19, modifiers)),
        Key::F9 => Some(tilde(20, modifiers)),
        Key::F10 => Some(tilde(21, modifiers)),
        Key::F11 => Some(tilde(23, modifiers)),
        Key::F12 => Some(tilde(24, modifiers)),
        Key::F13 => Some(tilde(25, modifiers)),
        Key::F14 => Some(tilde(26, modifiers)),
        Key::F15 => Some(tilde(28, modifiers)),
        Key::F16 => Some(tilde(29, modifiers)),
        Key::F17 => Some(tilde(31, modifiers)),
        Key::F18 => Some(tilde(32, modifiers)),
        Key::F19 => Some(tilde(33, modifiers)),
        Key::F20 => Some(tilde(34, modifiers)),
        _ => {
            // Alt/Meta modified printable keys are normally delivered through
            // Event::Text; control keys have no text event.
            let ch = key_char(key, modifiers.shift)?;
            let ctrl = modifiers.ctrl || modifiers.mac_cmd;
            if ctrl {
                let code = control_code(ch)?;
                let mut bytes = Vec::new();
                if modifiers.alt && alt_is_meta {
                    bytes.push(0x1b);
                }
                bytes.push(code);
                return Some(bytes);
            }
            None
        }
    }
}

fn function_key(number: u32, modifiers: &Modifiers) -> Vec<u8> {
    if modifier_code(modifiers) <= 1 {
        let final_byte = match number {
            1 => 'P',
            2 => 'Q',
            3 => 'R',
            _ => 'S',
        };
        return ss3(final_byte);
    }
    let final_byte = match number {
        1 => 'P',
        2 => 'Q',
        3 => 'R',
        _ => 'S',
    };
    csi_modified(final_byte, modifiers)
}

/// Encode text input. `Ctrl`-modified text is dropped because the key press
/// already produced the control byte.
pub fn encode_text(text: &str, modifiers: &Modifiers, alt_is_meta: bool) -> Vec<u8> {
    if text.is_empty() || modifiers.ctrl || modifiers.mac_cmd {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    if modifiers.alt && alt_is_meta {
        bytes.push(0x1b);
    }
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

/// Encode all keyboard events in an egui event batch, in order.
pub fn encode_events(
    events: &[Event],
    mode: TermMode,
    alt_is_meta: bool,
) -> Vec<u8> {
    let mut output = Vec::new();
    let mut modifiers = Modifiers::default();
    for event in events {
        match event {
            Event::Key { key, pressed: true, modifiers: mods, .. } => {
                modifiers = *mods;
                if let Some(bytes) = encode_key(*key, mods, mode, alt_is_meta) {
                    output.extend_from_slice(&bytes);
                }
            }
            Event::Text(text) => {
                output.extend_from_slice(&encode_text(text, &modifiers, alt_is_meta));
            }
            _ => {}
        }
    }
    output
}

// ---------------------------------------------------------------------------
// Mouse

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
}

/// Encode a mouse report. `column`/`row` are zero-based terminal cells.
pub fn encode_mouse(
    action: MouseAction,
    button: u8,
    column: usize,
    row: usize,
    mode: TermMode,
) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    if action == MouseAction::Motion
        && !mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
    {
        return None;
    }

    let mut code = match action {
        MouseAction::Press | MouseAction::Release | MouseAction::Motion => button,
        MouseAction::WheelUp => 64,
        MouseAction::WheelDown => 65,
        MouseAction::WheelLeft => 66,
        MouseAction::WheelRight => 67,
    };
    if action == MouseAction::Motion {
        code = code.saturating_add(32);
    }
    let release = action == MouseAction::Release;
    let x = column.saturating_add(1);
    let y = row.saturating_add(1);

    if mode.contains(TermMode::SGR_MOUSE) {
        let final_byte = if release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{};{};{}{}", code, x, y, final_byte).into_bytes());
    }

    if x > 223 || y > 223 {
        return None;
    }
    let release_code = if release { 3 } else { code };
    Some(vec![
        0x1b,
        b'[',
        b'M',
        (32 + release_code) as u8,
        (32 + x) as u8,
        (32 + y) as u8,
    ])
}

pub fn encode_focus(mode: TermMode, focused: bool) -> Option<Vec<u8>> {
    if !mode.contains(TermMode::FOCUS_IN_OUT) {
        return None;
    }
    Some(if focused { b"\x1b[I".to_vec() } else { b"\x1b[O".to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_keys() {
        let modifiers = Modifiers { ctrl: true, ..Default::default() };
        assert_eq!(
            encode_key(Key::A, &modifiers, TermMode::empty(), true),
            Some(vec![0x01])
        );
        assert_eq!(
            encode_key(Key::C, &modifiers, TermMode::empty(), true),
            Some(vec![0x03])
        );
    }

    #[test]
    fn arrows_respect_application_mode() {
        let modifiers = Modifiers::default();
        assert_eq!(
            encode_key(Key::ArrowUp, &modifiers, TermMode::empty(), true),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            encode_key(Key::ArrowUp, &modifiers, TermMode::APP_CURSOR, true),
            Some(b"\x1bOA".to_vec())
        );
        let ctrl = Modifiers { ctrl: true, ..Default::default() };
        assert_eq!(
            encode_key(Key::ArrowLeft, &ctrl, TermMode::empty(), true),
            Some(b"\x1b[1;5D".to_vec())
        );
    }

    #[test]
    fn alt_prefixes_text() {
        let modifiers = Modifiers { alt: true, ..Default::default() };
        assert_eq!(encode_text("f", &modifiers, true), b"\x1bf");
        assert_eq!(encode_text("f", &modifiers, false), b"f");
    }

    #[test]
    fn function_keys() {
        let modifiers = Modifiers::default();
        assert_eq!(encode_key(Key::F1, &modifiers, TermMode::empty(), true), Some(b"\x1bOP".to_vec()));
        assert_eq!(encode_key(Key::F5, &modifiers, TermMode::empty(), true), Some(b"\x1b[15~".to_vec()));
        let shift = Modifiers { shift: true, ..Default::default() };
        assert_eq!(encode_key(Key::F5, &shift, TermMode::empty(), true), Some(b"\x1b[15;2~".to_vec()));
    }

    #[test]
    fn paste_normalization() {
        assert_eq!(normalize_paste_line_endings("a\nb\r\nc"), "a\rb\rc");
        assert_eq!(normalize_paste("a\nb", true, false), "a b");
        assert_eq!(normalize_paste("  a\n", false, true), "a");
        let bytes = encode_paste("hi", TermMode::BRACKETED_PASTE, true);
        assert_eq!(bytes, b"\x1b[200~hi\x1b[201~");
    }

    #[test]
    fn sgr_mouse_reports() {
        let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        let report = encode_mouse(MouseAction::Press, 0, 4, 9, mode).unwrap();
        assert_eq!(report, b"\x1b[<0;5;10M".to_vec());
        let release = encode_mouse(MouseAction::Release, 0, 4, 9, mode).unwrap();
        assert_eq!(release, b"\x1b[<0;5;10m".to_vec());
        let wheel = encode_mouse(MouseAction::WheelUp, 0, 0, 0, mode).unwrap();
        assert_eq!(wheel, b"\x1b[<64;1;1M".to_vec());
    }

    #[test]
    fn legacy_mouse_reports() {
        let mode = TermMode::MOUSE_REPORT_CLICK;
        let report = encode_mouse(MouseAction::Press, 0, 0, 0, mode).unwrap();
        assert_eq!(report, vec![0x1b, b'[', b'M', 32, 33, 33]);
    }

    #[test]
    fn encoders_consume_batches_in_order() {
        let events = vec![
            Event::Key {
                key: Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::default(),
            },
            Event::Text("a".into()),
        ];
        assert_eq!(encode_events(&events, TermMode::empty(), true), b"a");
    }
}