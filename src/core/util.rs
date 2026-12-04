//! Small shared helpers.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// A short, collision-resistant identifier for profiles and panes.
pub fn random_id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let count = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{now:x}{count:x}{:x}", std::process::id())
}

pub fn slugify(name: &str) -> String {
    let mut result = String::new();
    let mut last_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            result.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !result.is_empty() {
            result.push('-');
            last_dash = true;
        }
    }
    while result.ends_with('-') {
        result.pop();
    }
    if result.is_empty() {
        "profile".into()
    } else {
        result
    }
}

pub fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn is_directory(path: &Path) -> bool {
    path.is_dir()
}

/// Expand a leading `~` against the user's home directory.
pub fn expand_tilde(path: &str) -> String {
    if path == "~" {
        return home_dir().to_string_lossy().into_owned();
    }
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        return home_dir().join(rest).to_string_lossy().into_owned();
    }
    path.to_string()
}

/// Merge `overrides` into `base`. Names are compared case-insensitively on Windows.
pub fn merge_env(
    base: &mut std::collections::BTreeMap<String, String>,
    overrides: impl IntoIterator<Item = (String, String)>,
) {
    for (key, value) in overrides {
        if key.is_empty() {
            continue;
        }
        if cfg!(windows) {
            if let Some(existing) = base.keys().find(|k| k.eq_ignore_ascii_case(&key)).cloned() {
                if existing != key {
                    base.remove(&existing);
                }
            }
        }
        base.insert(key, value);
    }
}

fn find_env<'a>(
    env: &'a std::collections::BTreeMap<String, String>,
    name: &str,
) -> Option<&'a String> {
    if let Some(value) = env.get(name) {
        return Some(value);
    }
    if cfg!(windows) {
        return env
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value);
    }
    None
}

/// Expand `%VAR%` and `$VAR`/`${VAR}` references in profile environment values.
pub fn substitute_env(
    value: &str,
    env: &std::collections::BTreeMap<String, String>,
) -> String {
    let mut result = String::new();
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '%' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '%') {
                let name: String = chars[i + 1..i + 1 + end].iter().collect();
                if !name.is_empty() {
                    result.push_str(find_env(env, &name).map(String::as_str).unwrap_or(""));
                    i += end + 2;
                    continue;
                }
            }
        } else if ch == '$' && i + 1 < chars.len() {
            if chars[i + 1] == '{' {
                if let Some(end) = chars[i + 2..].iter().position(|&c| c == '}') {
                    let name: String = chars[i + 2..i + 2 + end].iter().collect();
                    result.push_str(find_env(env, &name).map(String::as_str).unwrap_or(""));
                    i += end + 3;
                    continue;
                }
            } else {
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                if end > start {
                    let name: String = chars[start..end].iter().collect();
                    result.push_str(find_env(env, &name).map(String::as_str).unwrap_or(""));
                    i = end;
                    continue;
                }
            }
        }
        result.push(ch);
        i += 1;
    }
    result
}

/// Escape a string for a POSIX shell single-quoted argument.
pub fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Quote an argument for `cmd.exe`.
pub fn cmd_quote(value: &str) -> String {
    if value.contains(' ') || value.contains('&') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// Escape a value for use inside a `gsettings`-like argument is not needed.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek() {
                Some('[') => {
                    chars.next();
                    // CSI: consume until a final byte in @..~
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    // OSC: consume until BEL or ST
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                _ => {
                    chars.next();
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn truncate_middle(value: &str, max: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= max || max < 5 {
        return value.to_string();
    }
    let head = (max - 1) / 2;
    let tail = max - 1 - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(any(windows, test))]
fn windows_path_from_osc7(path: &str) -> Option<PathBuf> {
    // A drive-letter URL is a Windows path. A path without a drive is a Linux
    // path reported by WSL; keep it absolute so the WSL launcher can pass it
    // through --cd.
    if path.len() >= 3
        && path.as_bytes()[0] == b'/'
        && path.as_bytes()[1].is_ascii_alphabetic()
        && path.as_bytes()[2] == b':'
    {
        return Some(PathBuf::from(path[1..].replace('/', "\\")));
    }
    path.starts_with('/').then(|| PathBuf::from(path))
}

/// Convert an OSC 7 `file://` URL into a local path.
pub fn cwd_from_osc7(value: &str) -> Option<PathBuf> {
    if let Ok(url) = url::Url::parse(value) {
        if url.scheme() != "file" {
            return None;
        }
        if let Some(host) = url.host_str() {
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                // Keep UNC paths intact on Windows.
                #[cfg(windows)]
                {
                    let path = url.path().replace('/', "\\");
                    return Some(PathBuf::from(format!("\\\\{host}{path}")));
                }
                #[cfg(not(windows))]
                {
                    return None;
                }
            }
        }
        let path = percent_encoding::percent_decode_str(url.path())
            .decode_utf8_lossy()
            .into_owned();
        #[cfg(windows)]
        if let Some(path) = windows_path_from_osc7(&path) {
            return Some(path);
        }
        if let Ok(path) = url.to_file_path() {
            return Some(path);
        }
        #[cfg(not(windows))]
        {
            return Some(PathBuf::from(path));
        }
    }
    if value.starts_with('/') || value.starts_with('~') {
        return Some(PathBuf::from(expand_tilde(value)));
    }
    None
}

pub fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into())
            .split(';')
            .map(|x| x.to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path) {
        let direct = dir.join(name);
        if direct.is_file() {
            return Some(direct);
        }
        if cfg!(windows) {
            for ext in &exts {
                if ext.is_empty() {
                    continue;
                }
                let candidate = dir.join(format!("{name}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Key names for global hotkey registration on Windows (VK codes).
pub fn hotkey_to_vk(hotkey: &super::hotkeys::Hotkey) -> Option<u32> {
    use egui::Key;
    let vk = match hotkey.key {
        Key::A => 0x41,
        Key::B => 0x42,
        Key::C => 0x43,
        Key::D => 0x44,
        Key::E => 0x45,
        Key::F => 0x46,
        Key::G => 0x47,
        Key::H => 0x48,
        Key::I => 0x49,
        Key::J => 0x4A,
        Key::K => 0x4B,
        Key::L => 0x4C,
        Key::M => 0x4D,
        Key::N => 0x4E,
        Key::O => 0x4F,
        Key::P => 0x50,
        Key::Q => 0x51,
        Key::R => 0x52,
        Key::S => 0x53,
        Key::T => 0x54,
        Key::U => 0x55,
        Key::V => 0x56,
        Key::W => 0x57,
        Key::X => 0x58,
        Key::Y => 0x59,
        Key::Z => 0x5A,
        Key::Num0 => 0x30,
        Key::Num1 => 0x31,
        Key::Num2 => 0x32,
        Key::Num3 => 0x33,
        Key::Num4 => 0x34,
        Key::Num5 => 0x35,
        Key::Num6 => 0x36,
        Key::Num7 => 0x37,
        Key::Num8 => 0x38,
        Key::Num9 => 0x39,
        Key::F1 => 0x70,
        Key::F2 => 0x71,
        Key::F3 => 0x72,
        Key::F4 => 0x73,
        Key::F5 => 0x74,
        Key::F6 => 0x75,
        Key::F7 => 0x76,
        Key::F8 => 0x77,
        Key::F9 => 0x78,
        Key::F10 => 0x79,
        Key::F11 => 0x7A,
        Key::F12 => 0x7B,
        Key::Space => 0x20,
        Key::Enter => 0x0D,
        Key::Tab => 0x09,
        Key::Escape => 0x1B,
        Key::Backspace => 0x08,
        Key::Delete => 0x2E,
        Key::Insert => 0x2D,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::ArrowLeft => 0x25,
        Key::ArrowUp => 0x26,
        Key::ArrowRight => 0x27,
        Key::ArrowDown => 0x28,
        _ => return None,
    };
    Some(vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_environment() {
        let mut env = std::collections::BTreeMap::new();
        env.insert("HOME".into(), "/home/user".into());
        env.insert("A".into(), "1".into());
        assert_eq!(substitute_env("$HOME/x", &env), "/home/user/x");
        assert_eq!(substitute_env("${HOME}/x", &env), "/home/user/x");
        assert_eq!(substitute_env("%A%-x", &env), "1-x");
        assert_eq!(substitute_env("no vars", &env), "no vars");
    }

    #[test]
    fn windows_osc7_paths_keep_drives_and_wsl_roots() {
        assert_eq!(
            windows_path_from_osc7("/C:/Users/me"),
            Some(PathBuf::from(r"C:\Users\me"))
        );
        assert_eq!(
            windows_path_from_osc7("/home/me"),
            Some(PathBuf::from("/home/me"))
        );
        assert_eq!(windows_path_from_osc7("relative/path"), None);
    }

    #[test]
    fn slugifies_names() {
        assert_eq!(slugify("My SSH profile!"), "my-ssh-profile");
        assert_eq!(slugify("!!!"), "profile");
    }

    #[test]
    fn truncates_in_the_middle() {
        assert_eq!(truncate_middle("abcdefghij", 7), "abc…hij");
        assert_eq!(truncate_middle("abc", 10), "abc");
    }

    #[test]
    fn strips_ansi() {
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m"), "red");
        assert_eq!(strip_ansi("\x1b]0;title\x07text"), "text");
    }
}