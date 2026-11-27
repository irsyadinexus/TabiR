//! Plugin registry and native plugin loader.
//!
//! Built-in functionality is compiled in. Third-party native plugins can be
//! placed in `<config>/plugins` and export `tabir_plugin_init`.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::core::config::Config;

pub const ABI_VERSION: u32 = 1;

pub type PluginCallback = unsafe extern "C" fn() -> *const c_char;

#[repr(C)]
pub struct PluginApi {
    pub abi_version: u32,
    pub register_command: Option<
        unsafe extern "C" fn(id: *const c_char, description: *const c_char, callback: PluginCallback),
    >,
    pub register_plugin: Option<
        unsafe extern "C" fn(name: *const c_char, version: *const c_char),
    >,
}

#[derive(Clone)]
pub struct PluginCommand {
    pub id: String,
    pub description: String,
    pub callback: PluginCallback,
}

#[derive(Clone)]
pub struct PluginInfo {
    pub name: String,
    pub version: String,
    pub kind: String,
    pub path: Option<PathBuf>,
    pub enabled: bool,
}

struct GlobalRegistration {
    commands: Vec<PluginCommand>,
    plugin_name: Option<String>,
    plugin_version: Option<String>,
}

static REGISTRATION: Mutex<GlobalRegistration> = Mutex::new(GlobalRegistration {
    commands: Vec::new(),
    plugin_name: None,
    plugin_version: None,
});

unsafe extern "C" fn register_command(
    id: *const c_char,
    description: *const c_char,
    callback: PluginCallback,
) {
    if id.is_null() {
        return;
    }
    let Ok(id) = CStr::from_ptr(id).to_str() else {
        return;
    };
    let description = if description.is_null() {
        String::new()
    } else {
        CStr::from_ptr(description).to_str().unwrap_or_default().to_string()
    };
    if let Ok(mut registration) = REGISTRATION.lock() {
        registration.commands.push(PluginCommand {
            id: id.to_string(),
            description,
            callback,
        });
    }
}

unsafe extern "C" fn register_plugin(name: *const c_char, version: *const c_char) {
    if let Ok(mut registration) = REGISTRATION.lock() {
        if !name.is_null() {
            registration.plugin_name = CStr::from_ptr(name).to_str().ok().map(str::to_string);
        }
        if !version.is_null() {
            registration.plugin_version =
                CStr::from_ptr(version).to_str().ok().map(str::to_string);
        }
    }
}

pub struct PluginHost {
    pub info: Vec<PluginInfo>,
    pub commands: Vec<PluginCommand>,
    pub dirs: Vec<PathBuf>,
    libraries: Vec<libloading::Library>,
    blacklist: Vec<String>,
}

impl PluginHost {
    pub fn new(config_dir: &Path, config: &Config) -> Self {
        let mut dirs = vec![config_dir.join("plugins")];
        if let Some(exe_dir) = crate::core::config::executable_dir() {
            dirs.push(exe_dir.join("plugins"));
        }
        let mut host = Self {
            info: builtin_plugins(config),
            commands: Vec::new(),
            dirs,
            libraries: Vec::new(),
            blacklist: config.plugin_blacklist.clone(),
        };
        host.load_native_plugins();
        host
    }

    pub fn reload(&mut self, config: &Config) {
        self.blacklist = config.plugin_blacklist.clone();
        self.info = builtin_plugins(config);
        self.commands.clear();
        self.libraries.clear();
        self.load_native_plugins();
    }

    pub fn load_native_plugins(&mut self) {
        for dir in self.dirs.clone() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let extension = path
                    .extension()
                    .and_then(|value| value.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if !matches!(extension.as_str(), "dll" | "so" | "dylib") {
                    continue;
                }
                let name = path
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .unwrap_or("plugin")
                    .to_string();
                if self.blacklist.iter().any(|item| item == &name) {
                    self.info.push(PluginInfo {
                        name,
                        version: String::new(),
                        kind: "native".into(),
                        path: Some(path),
                        enabled: false,
                    });
                    continue;
                }
                match self.load_library(&path) {
                    Ok(mut loaded) => {
                        self.info.append(&mut loaded);
                    }
                    Err(error) => {
                        log::warn!("Could not load plugin {}: {error}", path.display());
                        self.info.push(PluginInfo {
                            name,
                            version: String::new(),
                            kind: "native (failed)".into(),
                            path: Some(path),
                            enabled: false,
                        });
                    }
                }
            }
        }
    }

    fn load_library(&mut self, path: &Path) -> Result<Vec<PluginInfo>, String> {
        unsafe {
            let library = libloading::Library::new(path).map_err(|error| error.to_string())?;
            let init: libloading::Symbol<unsafe extern "C" fn(*mut PluginApi) -> u32> = library
                .get(b"tabir_plugin_init")
                .map_err(|error| error.to_string())?;
            if let Ok(mut registration) = REGISTRATION.lock() {
                registration.commands.clear();
                registration.plugin_name = None;
                registration.plugin_version = None;
            }
            let mut api = PluginApi {
                abi_version: ABI_VERSION,
                register_command: Some(register_command),
                register_plugin: Some(register_plugin),
            };
            let version = init(&mut api);
            if version != ABI_VERSION {
                return Err(format!(
                    "unsupported plugin ABI version {version} (expected {ABI_VERSION})"
                ));
            }
            let mut registration = REGISTRATION
                .lock()
                .map_err(|_| "plugin registry lock poisoned".to_string())?;
            let commands = std::mem::take(&mut registration.commands);
            let name = registration
                .plugin_name
                .take()
                .unwrap_or_else(|| {
                    path.file_stem()
                        .and_then(|value| value.to_str())
                        .unwrap_or("plugin")
                        .to_string()
                });
            let plugin_version = registration.plugin_version.take().unwrap_or_default();
            drop(registration);
            self.commands.extend(commands);
            let info = PluginInfo {
                name,
                version: plugin_version,
                kind: "native".into(),
                path: Some(path.to_path_buf()),
                enabled: true,
            };
            self.libraries.push(library);
            Ok(vec![info])
        }
    }

    pub fn invoke(&self, command: &PluginCommand) -> Option<String> {
        unsafe {
            let ptr = (command.callback)();
            if ptr.is_null() {
                return None;
            }
            CStr::from_ptr(ptr).to_str().ok().map(str::to_string)
        }
    }

    pub fn plugin_views(&self) -> Vec<crate::ui::settings::PluginView> {
        self.info
            .iter()
            .map(|plugin| crate::ui::settings::PluginView {
                name: if plugin.version.is_empty() {
                    plugin.name.clone()
                } else {
                    format!("{} {}", plugin.name, plugin.version)
                },
                kind: plugin.kind.clone(),
                enabled: plugin.enabled,
            })
            .collect()
    }
}

fn builtin_plugins(config: &Config) -> Vec<PluginInfo> {
    const PLUGINS: &[(&str, &str, &str)] = &[
        ("tabir-core", "Core UI, profiles, hotkeys, config", "1.0.231"),
        ("tabir-terminal", "Terminal emulation and session middleware", "1.0.231"),
        ("tabir-local", "Local shell sessions", "1.0.231"),
        ("tabir-ssh", "SSH connections and login scripts", "1.0.231"),
        ("tabir-serial", "Serial port sessions", "1.0.231"),
        ("tabir-telnet", "Telnet and raw socket sessions", "1.0.231"),
        ("tabir-settings", "Settings UI", "1.0.231"),
        ("tabir-linkifier", "Clickable links in terminal output", "1.0.231"),
        ("tabir-community-color-schemes", "Community color scheme catalog", "1.0.231"),
        ("tabir-plugin-manager", "Plugin discovery and loading", "1.0.231"),
        ("tabir-desktop", "Desktop integration", "1.0.231"),
    ];
    PLUGINS
        .iter()
        .map(|(name, description, version)| PluginInfo {
            name: format!("{name} — {description}"),
            version: (*version).to_string(),
            kind: "built-in".into(),
            path: None,
            enabled: !config
                .plugin_blacklist
                .iter()
                .any(|blocked| blocked == name),
        })
        .collect()
}

/// Commands can be registered by native plugins. The returned string is an
/// action understood by the application (`new-tab`, `settings`, `profile:<id>`,
/// `url:<url>`, `command:<hotkey-action>`, `notify:<message>`).
pub fn command_result_to_action(result: &str) -> Option<&str> {
    if result.starts_with("notify:") {
        return Some(result);
    }
    None
}

pub fn c_string(value: &str) -> CString {
    CString::new(value).unwrap_or_default()
}

#[allow(dead_code)]
fn _abi_marker(_: *mut c_void) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_registry_holds_commands() {
        {
            let mut registration = REGISTRATION.lock().unwrap();
            registration.commands.clear();
        }
        let id = CString::new("hello").unwrap();
        let description = CString::new("Says hello").unwrap();
        unsafe {
            register_command(id.as_ptr(), description.as_ptr(), hello);
        }
        let registration = REGISTRATION.lock().unwrap();
        assert_eq!(registration.commands.len(), 1);
        assert_eq!(registration.commands[0].id, "hello");
    }

    unsafe extern "C" fn hello() -> *const c_char {
        CString::new("notify:hello")
            .unwrap()
            .into_raw()
    }
}