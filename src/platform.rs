//! Platform integration: bell, notifications, opening paths and the Windows
//! global hotkey.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub fn ring_bell() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
        MessageBeep(0xFFFF_FFFF);
    }
    #[cfg(not(windows))]
    {
        use std::io::Write;
        let _ = std::io::stderr().write_all(b"\x07");
        let _ = std::io::stderr().flush();
    }
}

pub fn notify(title: &str, body: &str) {
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("notify-send")
            .arg("--app-name=TabiR")
            .arg(title)
            .arg(body)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display notification {} with title {}",
            applescript_quote(body),
            applescript_quote(title)
        );
        let _ = std::process::Command::new("osascript")
            .args(["-e", &script])
            .spawn();
    }
    #[cfg(windows)]
    {
        let title = title.replace('\'', "''");
        let body = body.replace('\'', "''");
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             $n = New-Object System.Windows.Forms.NotifyIcon; \
             $n.Icon = [System.Drawing.SystemIcons]::Information; \
             $n.Visible = $true; \
             $n.ShowBalloonTip(5000, '{title}', '{body}', [System.Windows.Forms.ToolTipIcon]::Info); \
             Start-Sleep -Seconds 6; \
             $n.Dispose()"
        );
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

#[cfg(target_os = "macos")]
fn applescript_quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn open_path(path: &Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

pub struct GlobalHotkey {
    #[cfg(windows)]
    thread_id: u32,
    #[cfg(windows)]
    handle: Option<std::thread::JoinHandle<()>>,
    pub triggered: Arc<AtomicBool>,
}

impl GlobalHotkey {
    #[cfg(windows)]
    pub fn register(spec: &str, ctx: egui::Context) -> Option<Self> {
        let hotkey = crate::core::hotkeys::Hotkey::parse(spec)?;
        let vk = virtual_key(&hotkey)?;
        let mut modifiers = 0u32;
        if hotkey.alt {
            modifiers |= windows_sys::Win32::UI::Input::KeyboardAndMouse::MOD_ALT;
        }
        if hotkey.ctrl {
            modifiers |= windows_sys::Win32::UI::Input::KeyboardAndMouse::MOD_CONTROL;
        }
        if hotkey.shift {
            modifiers |= windows_sys::Win32::UI::Input::KeyboardAndMouse::MOD_SHIFT;
        }
        if hotkey.meta {
            modifiers |= windows_sys::Win32::UI::Input::KeyboardAndMouse::MOD_WIN;
        }
        let triggered = Arc::new(AtomicBool::new(false));
        let flag = triggered.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("tabir-global-hotkey".into())
            .spawn(move || unsafe {
                use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                    RegisterHotKey, UnregisterHotKey,
                };
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    DispatchMessageW, GetMessageW, TranslateMessage, MSG, WM_HOTKEY,
                };
                let thread_id =
                    windows_sys::Win32::System::Threading::GetCurrentThreadId();
                let registered = RegisterHotKey(0, 1, modifiers, vk as u32);
                let _ = tx.send((thread_id, registered != 0));
                if registered == 0 {
                    return;
                }
                let mut message: MSG = std::mem::zeroed();
                loop {
                    let result = GetMessageW(&mut message, 0, 0, 0);
                    if result == 0 || result == -1 {
                        break;
                    }
                    if message.message == WM_HOTKEY {
                        flag.store(true, Ordering::SeqCst);
                        ctx.request_repaint();
                    } else {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
                UnregisterHotKey(0, 1);
            })
            .ok()?;
        let (thread_id, registered) = rx.recv().ok()?;
        if !registered {
            let _ = handle.join();
            return None;
        }
        Some(Self {
            thread_id,
            handle: Some(handle),
            triggered,
        })
    }

    #[cfg(not(windows))]
    pub fn register(spec: &str, _ctx: egui::Context) -> Option<Self> {
        if !spec.trim().is_empty() {
            log::info!("Global hotkeys are only available on Windows; ignoring {spec:?}");
        }
        None
    }

    pub fn take_triggered(&self) -> bool {
        self.triggered.swap(false, Ordering::SeqCst)
    }
}

#[cfg(windows)]
impl Drop for GlobalHotkey {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                self.thread_id,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT,
                0,
                0,
            );
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(windows)]
fn virtual_key(hotkey: &crate::core::hotkeys::Hotkey) -> Option<u16> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse as key;
    let name = hotkey.key.name();
    if name.len() == 1 {
        let ch = name.chars().next()?;
        if ch.is_ascii_alphanumeric() {
            return Some(ch.to_ascii_uppercase() as u16);
        }
    }
    let vk = match name {
        "Escape" => key::VK_ESCAPE,
        "Enter" => key::VK_RETURN,
        "Space" => key::VK_SPACE,
        "Tab" => key::VK_TAB,
        "Backspace" => key::VK_BACK,
        "Insert" => key::VK_INSERT,
        "Delete" => key::VK_DELETE,
        "Home" => key::VK_HOME,
        "End" => key::VK_END,
        "PageUp" => key::VK_PRIOR,
        "PageDown" => key::VK_NEXT,
        "ArrowLeft" => key::VK_LEFT,
        "ArrowUp" => key::VK_UP,
        "ArrowRight" => key::VK_RIGHT,
        "ArrowDown" => key::VK_DOWN,
        "Minus" => key::VK_OEM_MINUS,
        "Plus" | "Equals" => key::VK_OEM_PLUS,
        "Comma" => key::VK_OEM_COMMA,
        "Period" => key::VK_OEM_PERIOD,
        "Slash" => key::VK_OEM_2,
        "Backslash" => key::VK_OEM_5,
        "Semicolon" => key::VK_OEM_1,
        "Quote" => key::VK_OEM_7,
        "OpenBracket" => key::VK_OEM_4,
        "CloseBracket" => key::VK_OEM_6,
        "Backtick" => key::VK_OEM_3,
        other => {
            if let Some(number) = other.strip_prefix('F').and_then(|value| value.parse::<u16>().ok())
            {
                if (1..=24).contains(&number) {
                    return Some(key::VK_F1 + number - 1);
                }
            }
            return None;
        }
    };
    Some(vk)
}