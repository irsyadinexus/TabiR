//! Profiles: local shells, SSH, serial, telnet, groups and quick connect.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping as YamlMap, Value as Yaml};

use super::config::{Config, RecentProfile};
use super::schemes::TerminalColorScheme;
use super::util::{expand_tilde, find_in_path, home_dir, random_id, slugify};

// ---------------------------------------------------------------------------
// Options

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct InputOptions {
    pub backspace: String,
}

impl Default for InputOptions {
    fn default() -> Self {
        Self { backspace: "backspace".into() }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LoginScript {
    pub expect: String,
    pub send: String,
    pub is_regex: Option<bool>,
    pub optional: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StreamProcessingOptions {
    pub input_mode: Option<String>,
    pub output_mode: Option<String>,
    pub input_newlines: Option<String>,
    pub output_newlines: Option<String>,
}

impl Default for StreamProcessingOptions {
    fn default() -> Self {
        Self {
            input_mode: None,
            output_mode: None,
            input_newlines: None,
            output_newlines: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LocalOptions {
    pub restore_from_pty_id: Option<String>,
    pub command: String,
    pub args: Vec<String>,
    pub home_dir_args: Vec<String>,
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    pub width: Option<u16>,
    pub height: Option<u16>,
    pub shell_type: Option<String>,
    pub pause_after_exit: bool,
    pub run_as_administrator: bool,
    pub fs_base: Option<String>,
    pub terminal_color_scheme: Option<TerminalColorScheme>,
    pub scripts: Vec<LoginScript>,
    pub input: InputOptions,
    #[serde(flatten)]
    pub extra: YamlMap,
}

impl Default for LocalOptions {
    fn default() -> Self {
        Self {
            restore_from_pty_id: None,
            command: default_local_command(),
            args: Vec::new(),
            home_dir_args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            width: None,
            height: None,
            shell_type: None,
            pause_after_exit: false,
            run_as_administrator: false,
            fs_base: None,
            terminal_color_scheme: None,
            scripts: Vec::new(),
            input: InputOptions::default(),
            extra: YamlMap::new(),
        }
    }
}

fn default_local_command() -> String {
    if cfg!(windows) {
        "cmd.exe".into()
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ForwardedPort {
    #[serde(rename = "type")]
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub target_address: String,
    pub target_port: u16,
    pub description: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SshAlgorithms {
    pub hmac: Vec<String>,
    pub kex: Vec<String>,
    pub cipher: Vec<String>,
    pub server_host_key: Vec<String>,
    pub compression: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SshOptions {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Option<String>,
    pub password: Option<String>,
    pub private_keys: Vec<String>,
    pub keepalive_interval: u64,
    pub keepalive_count_max: u32,
    pub ready_timeout: Option<u64>,
    pub x11: bool,
    pub skip_banner: bool,
    pub jump_host: Option<String>,
    pub agent_forward: bool,
    pub warn_on_close: Option<bool>,
    pub algorithms: SshAlgorithms,
    pub proxy_command: Option<String>,
    pub forwarded_ports: Vec<ForwardedPort>,
    pub scripts: Vec<LoginScript>,
    pub socks_proxy_host: Option<String>,
    pub socks_proxy_port: Option<u16>,
    pub http_proxy_host: Option<String>,
    pub http_proxy_port: Option<u16>,
    pub reuse_session: bool,
    pub input: InputOptions,
    pub cwd: Option<String>,
    pub remember_cwd: bool,
    pub term: Option<String>,
    pub terminal_color_scheme: Option<TerminalColorScheme>,
    #[serde(flatten)]
    pub extra: YamlMap,
}

impl Default for SshOptions {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 22,
            user: "root".into(),
            auth: None,
            password: None,
            private_keys: Vec::new(),
            keepalive_interval: 5000,
            keepalive_count_max: 10,
            ready_timeout: None,
            x11: false,
            skip_banner: false,
            jump_host: None,
            agent_forward: false,
            warn_on_close: None,
            algorithms: SshAlgorithms::default(),
            proxy_command: None,
            forwarded_ports: Vec::new(),
            scripts: Vec::new(),
            socks_proxy_host: None,
            socks_proxy_port: None,
            http_proxy_host: None,
            http_proxy_port: None,
            reuse_session: true,
            input: InputOptions::default(),
            cwd: None,
            remember_cwd: false,
            term: Some("xterm-256color".into()),
            terminal_color_scheme: None,
            extra: YamlMap::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SerialOptions {
    pub port: Option<String>,
    pub baudrate: Option<u32>,
    pub databits: u8,
    pub stopbits: u8,
    pub parity: String,
    pub rtscts: bool,
    pub xon: bool,
    pub xoff: bool,
    pub xany: bool,
    pub input_mode: Option<String>,
    pub output_mode: Option<String>,
    pub input_newlines: Option<String>,
    pub output_newlines: Option<String>,
    pub scripts: Vec<LoginScript>,
    pub slow_send: bool,
    pub input: InputOptions,
    pub terminal_color_scheme: Option<TerminalColorScheme>,
    #[serde(flatten)]
    pub extra: YamlMap,
}

impl Default for SerialOptions {
    fn default() -> Self {
        Self {
            port: None,
            baudrate: None,
            databits: 8,
            stopbits: 1,
            parity: "none".into(),
            rtscts: false,
            xon: false,
            xoff: false,
            xany: false,
            input_mode: None,
            output_mode: None,
            input_newlines: None,
            output_newlines: None,
            scripts: Vec::new(),
            slow_send: false,
            input: InputOptions::default(),
            terminal_color_scheme: None,
            extra: YamlMap::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TelnetOptions {
    pub host: Option<String>,
    pub port: Option<u16>,
    pub input_mode: Option<String>,
    pub output_mode: Option<String>,
    pub input_newlines: Option<String>,
    pub output_newlines: Option<String>,
    pub scripts: Vec<LoginScript>,
    pub input: InputOptions,
    pub terminal_color_scheme: Option<TerminalColorScheme>,
    #[serde(flatten)]
    pub extra: YamlMap,
}

impl Default for TelnetOptions {
    fn default() -> Self {
        Self {
            host: None,
            port: Some(23),
            input_mode: None,
            output_mode: None,
            input_newlines: None,
            output_newlines: Some("crlf".into()),
            scripts: Vec::new(),
            input: InputOptions::default(),
            terminal_color_scheme: None,
            extra: YamlMap::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum TypedOptions {
    Local(LocalOptions),
    Ssh(SshOptions),
    Serial(SerialOptions),
    Telnet(TelnetOptions),
    Unknown(Yaml),
}

// ---------------------------------------------------------------------------
// Profiles

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    pub group: Option<String>,
    pub options: Yaml,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub disable_dynamic_title: bool,
    pub behavior_on_session_end: Option<String>,
    pub weight: f64,
    pub is_builtin: bool,
    pub is_template: bool,
    pub clear_service_messages_on_connect: bool,
    #[serde(flatten)]
    pub extra: YamlMap,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: String::new(),
            name: String::new(),
            group: None,
            options: Yaml::Mapping(YamlMap::new()),
            icon: None,
            color: None,
            disable_dynamic_title: false,
            behavior_on_session_end: None,
            weight: 0.0,
            is_builtin: false,
            is_template: false,
            clear_service_messages_on_connect: false,
            extra: YamlMap::new(),
        }
    }
}

impl Profile {
    pub fn new(kind: &str, name: &str) -> Self {
        Self {
            id: format!("{kind}:custom:{}:{}", slugify(name), random_id()),
            kind: kind.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    pub fn with_options<T: Serialize>(mut self, options: &T) -> Self {
        self.options = serde_yaml::to_value(options).unwrap_or_else(|_| Yaml::Mapping(YamlMap::new()));
        self
    }

    pub fn icon(&self) -> &str {
        if let Some(icon) = &self.icon {
            return icon;
        }
        match self.kind.as_str() {
            "local" => "terminal",
            "ssh" => "ssh",
            "serial" => "serial",
            "telnet" => "network",
            _ => "terminal",
        }
    }

    pub fn description(&self, config: &Config) -> String {
        match self.typed_options(config) {
            TypedOptions::Local(options) => {
                if options.command.is_empty() {
                    self.name.clone()
                } else {
                    options.command
                }
            }
            TypedOptions::Ssh(options) => {
                if options.host.is_empty() {
                    self.name.clone()
                } else {
                    format!("{}@{}:{}", options.user, options.host, options.port)
                }
            }
            TypedOptions::Serial(options) => options.port.unwrap_or_else(|| self.name.clone()),
            TypedOptions::Telnet(options) => format!(
                "{}:{}",
                options.host.unwrap_or_default(),
                options.port.unwrap_or(23)
            ),
            TypedOptions::Unknown(_) => self.name.clone(),
        }
    }

    pub fn merged_options(&self, config: &Config) -> Yaml {
        let mut base = config.profile_defaults_for(&self.kind);
        super::config::merge_yaml(&mut base, self.options.clone());
        base
    }

    pub fn typed_options(&self, config: &Config) -> TypedOptions {
        let value = self.merged_options(config);
        let parsed = match self.kind.as_str() {
            "local" => serde_yaml::from_value::<LocalOptions>(value.clone()).ok().map(TypedOptions::Local),
            "ssh" => serde_yaml::from_value::<SshOptions>(value.clone()).ok().map(TypedOptions::Ssh),
            "serial" => serde_yaml::from_value::<SerialOptions>(value.clone()).ok().map(TypedOptions::Serial),
            "telnet" => serde_yaml::from_value::<TelnetOptions>(value.clone()).ok().map(TypedOptions::Telnet),
            _ => None,
        };
        parsed.unwrap_or(TypedOptions::Unknown(value))
    }

    pub fn terminal_color_scheme(&self, config: &Config) -> Option<TerminalColorScheme> {
        match self.typed_options(config) {
            TypedOptions::Local(o) => o.terminal_color_scheme,
            TypedOptions::Ssh(o) => o.terminal_color_scheme,
            TypedOptions::Serial(o) => o.terminal_color_scheme,
            TypedOptions::Telnet(o) => o.terminal_color_scheme,
            TypedOptions::Unknown(_) => None,
        }
    }

    pub fn to_recent(&self) -> RecentProfile {
        RecentProfile {
            id: self.id.clone(),
            kind: self.kind.clone(),
            name: self.name.clone(),
            options: self.options.clone(),
        }
    }

    pub fn from_recent(recent: &RecentProfile) -> Self {
        Self {
            id: recent.id.clone(),
            kind: recent.kind.clone(),
            name: recent.name.clone(),
            options: recent.options.clone(),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProfileGroup {
    pub id: String,
    pub parent_group_id: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub name: String,
    pub profiles: Vec<Profile>,
    pub defaults: Yaml,
    pub editable: bool,
    #[serde(flatten)]
    pub extra: YamlMap,
}

impl Default for ProfileGroup {
    fn default() -> Self {
        Self {
            id: String::new(),
            parent_group_id: None,
            icon: None,
            color: None,
            name: String::new(),
            profiles: Vec::new(),
            defaults: Yaml::Null,
            editable: true,
            extra: YamlMap::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Shell detection

#[derive(Clone, Debug)]
pub struct Shell {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub home_dir_args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub fs_base: Option<String>,
    pub cwd: Option<String>,
    pub icon: Option<String>,
    pub shell_type: Option<String>,
    pub hidden: bool,
}

fn which(name: &str) -> Option<PathBuf> {
    find_in_path(name)
}

fn file_if_exists(path: impl AsRef<Path>) -> Option<PathBuf> {
    let path = path.as_ref();
    path.is_file().then(|| path.to_path_buf())
}

pub fn detect_shells() -> Vec<Shell> {
    let mut shells = Vec::new();
    if cfg!(windows) {
        detect_windows_shells(&mut shells);
    } else {
        detect_unix_shells(&mut shells);
    }
    if shells.is_empty() {
        let command = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
        shells.push(Shell {
            id: "default".into(),
            name: "Default".into(),
            command: command.into(),
            args: Vec::new(),
            home_dir_args: Vec::new(),
            env: BTreeMap::new(),
            fs_base: None,
            cwd: None,
            icon: Some("terminal".into()),
            shell_type: Some(if cfg!(windows) { "cmd" } else { "unix" }.into()),
            hidden: false,
        });
    }
    shells
}

fn default_shell_source(builtins: &[Profile]) -> Option<&Profile> {
    ["local:powershell-core", "local:powershell"]
        .iter()
        .find_map(|id| builtins.iter().find(|p| p.id == *id))
        .or_else(|| builtins.first())
}

fn detect_unix_shells(shells: &mut Vec<Shell>) {
    let mut paths: Vec<String> = Vec::new();
    for file in ["/etc/shells", "/usr/share/defaults/etc/shells"] {
        if let Ok(source) = std::fs::read_to_string(file) {
            for line in source.lines() {
                let line = line.trim();
                if !line.is_empty() && !line.starts_with('#') {
                    paths.push(line.to_string());
                }
            }
            break;
        }
    }
    if let Ok(shell) = std::env::var("SHELL") {
        if !shell.is_empty() {
            paths.push(shell);
        }
    }
    let user_shell = std::env::var("SHELL").ok();
    if let Some(shell) = &user_shell {
        if Path::new(shell).is_file() {
            shells.push(Shell {
                id: "default".into(),
                name: "User default".into(),
                command: shell.clone(),
                args: Vec::new(),
                home_dir_args: Vec::new(),
                env: BTreeMap::new(),
                fs_base: None,
                cwd: None,
                icon: Some("terminal".into()),
                shell_type: Some("unix".into()),
                hidden: false,
            });
        }
    }
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        if !Path::new(&path).is_file() {
            continue;
        }
        let identity = std::fs::canonicalize(&path)
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|_| path.clone());
        if !seen.insert(identity) {
            continue;
        }
        let name = Path::new(&path)
            .file_name()
            .map(|x| x.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        shells.push(Shell {
            id: slugify(&path),
            name,
            command: path,
            args: vec!["-l".into()],
            home_dir_args: Vec::new(),
            env: BTreeMap::new(),
            fs_base: None,
            cwd: None,
            icon: Some("terminal".into()),
            shell_type: Some("unix".into()),
            hidden: false,
        });
    }
    shells.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
}

fn detect_windows_shells(shells: &mut Vec<Shell>) {
    let identification = std::env::var("TABIR_IDENTIFICATION").unwrap_or_default();
    let mut windows_env = BTreeMap::new();
    if identification == "wt" {
        windows_env.insert("WT_SESSION".to_string(), "0".to_string());
    }

    if let Some(path) = which("cmd.exe").or_else(|| file_if_exists("C:\\Windows\\System32\\cmd.exe")) {
        shells.push(Shell {
            id: "cmd".into(),
            name: "CMD".into(),
            command: path.to_string_lossy().into_owned(),
            args: Vec::new(),
            home_dir_args: Vec::new(),
            env: windows_env.clone(),
            fs_base: None,
            cwd: None,
            icon: Some("cmd".into()),
            shell_type: Some("cmd".into()),
            hidden: false,
        });
    }

    let powershell_core = which("pwsh.exe").or_else(|| {
        let mut candidates = vec![
            home_dir().join("AppData\\Local\\Microsoft\\WindowsApps\\pwsh.exe"),
        ];
        for variable in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            if let Ok(root) = std::env::var(variable) {
                candidates.push(
                    Path::new(&root)
                        .join("PowerShell")
                        .join("7")
                        .join("pwsh.exe"),
                );
            }
        }
        candidates.into_iter().find_map(file_if_exists)
    });
    if let Some(path) = powershell_core {
        shells.push(Shell {
            id: "powershell-core".into(),
            name: "PowerShell Core".into(),
            command: path.to_string_lossy().into_owned(),
            args: vec!["-nologo".into()],
            home_dir_args: Vec::new(),
            env: windows_env.clone(),
            fs_base: None,
            cwd: None,
            icon: Some("powershell".into()),
            shell_type: Some("powershell".into()),
            hidden: false,
        });
    }

    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let powershell = file_if_exists(format!(
        "{system_root}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"
    ))
    .or_else(|| which("powershell.exe"));
    if let Some(path) = powershell {
        shells.push(Shell {
            id: "powershell".into(),
            name: "Windows PowerShell".into(),
            command: path.to_string_lossy().into_owned(),
            args: vec!["-nologo".into()],
            home_dir_args: Vec::new(),
            env: windows_env.clone(),
            fs_base: None,
            cwd: None,
            icon: Some("powershell".into()),
            shell_type: Some("powershell".into()),
            hidden: false,
        });
    }

    let git_bash = [
        "C:\\Program Files\\Git\\bin\\bash.exe",
        "C:\\Program Files (x86)\\Git\\bin\\bash.exe",
    ]
    .iter()
    .find_map(|path| file_if_exists(path))
    .or_else(|| which("bash.exe"));
    if let Some(path) = git_bash {
        ships_git_bash(shells, &path, windows_env.clone());
    }

    detect_wsl(shells, &system_root);
}

fn ships_git_bash(shells: &mut Vec<Shell>, path: &Path, env: BTreeMap<String, String>) {
    shells.push(Shell {
        id: "git-bash".into(),
        name: "Git Bash".into(),
        command: path.to_string_lossy().into_owned(),
        args: vec!["--login".into(), "-i".into()],
        home_dir_args: Vec::new(),
        env,
        fs_base: None,
        cwd: None,
        icon: Some("git-bash".into()),
        shell_type: Some("unix".into()),
        hidden: false,
    });
}

fn detect_wsl(shells: &mut Vec<Shell>, system_root: &str) {
    let wsl = PathBuf::from(format!("{system_root}\\System32\\wsl.exe"));
    if !wsl.is_file() {
        return;
    }
    let output = wsl_output(&wsl);
    let mut distros: Vec<String> = Vec::new();
    if let Some(bytes) = output {
        let text = if bytes.iter().take(64).any(|b| *b == 0) {
            decode_utf16le(&bytes)
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        for line in text.lines() {
            let line = line.trim().trim_matches('\u{feff}');
            if !line.is_empty() {
                distros.push(line.to_string());
            }
        }
    }

    let env = BTreeMap::from([
        ("TERM".to_string(), "xterm-color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
    ]);
    shells.push(Shell {
        id: "wsl".into(),
        name: "WSL / Default distro".into(),
        command: wsl.to_string_lossy().into_owned(),
        args: Vec::new(),
        home_dir_args: vec!["--cd".into(), "~".into()],
        env: env.clone(),
        fs_base: None,
        cwd: None,
        icon: Some("linux".into()),
        shell_type: Some("unix".into()),
        hidden: false,
    });

    for distro in distros {
        shells.push(Shell {
            id: format!("wsl-{}", slugify(&distro)),
            name: format!("WSL / {distro}"),
            command: wsl.to_string_lossy().into_owned(),
            args: vec!["-d".into(), distro.clone()],
            home_dir_args: vec!["--cd".into(), "~".into()],
            env: env.clone(),
            fs_base: Some(format!("\\\\wsl$\\{distro}")),
            cwd: None,
            icon: Some("linux".into()),
            shell_type: Some("unix".into()),
            hidden: false,
        });
    }
}

fn wsl_output(wsl: &Path) -> Option<Vec<u8>> {
    let mut child = Command::new(wsl)
        .args(["-l", "-q"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| log::debug!("Could not query WSL distros: {error}"))
        .ok()?;
    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let mut bytes = Vec::new();
                if let Some(mut stdout) = child.stdout.take() {
                    let _ = stdout.read_to_end(&mut bytes);
                }
                let _ = child.wait();
                return Some(bytes);
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                log::warn!("WSL distro detection timed out");
                return None;
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                log::debug!("Could not query WSL distros: {error}");
                return None;
            }
        }
    }
}

fn decode_utf16le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

// ---------------------------------------------------------------------------
// SSH config import

pub fn import_ssh_config() -> Vec<Profile> {
    let path = home_dir().join(".ssh").join("config");
    let Ok(source) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut current: Option<(String, BTreeMap<String, String>)> = None;
    let flush = |current: &mut Option<(String, BTreeMap<String, String>)>, result: &mut Vec<Profile>| {
        if let Some((host, values)) = current.take() {
            if host.contains('*') || host.contains('?') {
                return;
            }
            let mut options = SshOptions {
                host: values.get("hostname").cloned().unwrap_or_else(|| host.clone()),
                user: values.get("user").cloned().unwrap_or_else(|| "root".into()),
                ..Default::default()
            };
            if let Some(port) = values.get("port").and_then(|x| x.parse().ok()) {
                options.port = port;
            }
            if let Some(identity) = values.get("identityfile") {
                options.private_keys.push(expand_tilde(identity));
            }
            if let Some(proxy) = values.get("proxycommand") {
                options.proxy_command = Some(proxy.clone());
            }
            if let Some(jump) = values.get("proxyjump") {
                options.jump_host = Some(jump.clone());
            }
            result.push(
                Profile::new("ssh", &format!("SSH: {host}"))
                    .with_options(&options)
                    .with_builtin(true),
            );
            if let Some(profile) = result.last_mut() {
                profile.id = format!("ssh:config:{}", slugify(&host));
                profile.is_builtin = true;
            }
        }
    };
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let key = parts.next().unwrap_or("").to_ascii_lowercase();
        let value = parts.next().unwrap_or("").trim().to_string();
        if key == "host" {
            flush(&mut current, &mut result);
            let host = value.split_whitespace().next().unwrap_or("").to_string();
            if !host.is_empty() {
                current = Some((host, BTreeMap::new()));
            }
        } else if key == "match" {
            flush(&mut current, &mut result);
        } else if let Some((_, values)) = current.as_mut() {
            values.insert(key, value);
        }
    }
    flush(&mut current, &mut result);
    result
}

impl Profile {
    fn with_builtin(mut self, builtin: bool) -> Self {
        self.is_builtin = builtin;
        self
    }
}

// ---------------------------------------------------------------------------
// Service

#[derive(Debug)]
pub struct ProfilesService {
    pub shells: Vec<Shell>,
    pub serial_ports: Vec<String>,
    pub builtin: Vec<Profile>,
    pub last_error: Option<String>,
}

impl ProfilesService {
    pub fn new(config: &Config) -> Self {
        let shells = detect_shells();
        let mut service = Self {
            shells,
            serial_ports: Vec::new(),
            builtin: Vec::new(),
            last_error: None,
        };
        service.refresh_serial_ports();
        service.rebuild_builtins(config);
        service
    }

    pub fn refresh_serial_ports(&mut self) {
        match serial2::SerialPort::available_ports() {
            Ok(ports) => {
                self.serial_ports = ports
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                self.serial_ports.sort();
            }
            Err(err) => {
                log::debug!("Could not enumerate serial ports: {err}");
                self.serial_ports.clear();
            }
        }
    }

    pub fn rebuild_builtins(&mut self, _config: &Config) {
        let mut builtins = Vec::new();
        for shell in &self.shells {
            if shell.hidden {
                continue;
            }
            let options = LocalOptions {
                command: shell.command.clone(),
                args: shell.args.clone(),
                home_dir_args: shell.home_dir_args.clone(),
                env: shell.env.clone(),
                fs_base: shell.fs_base.clone(),
                cwd: shell.cwd.clone(),
                shell_type: shell.shell_type.clone(),
                width: None,
                height: None,
                ..Default::default()
            };
            let mut profile = Profile::new("local", &shell.name).with_options(&options);
            profile.id = format!("local:{}", shell.id);
            profile.icon = shell.icon.clone();
            profile.is_builtin = true;
            builtins.push(profile);
        }

        // Make sure the default profile id from the config exists. Prefer
        // PowerShell Core when available, then Windows PowerShell, then the
        // first detected shell.
        if !builtins.iter().any(|p| p.id == "local:default") {
            if let Some(source) = default_shell_source(&builtins).cloned() {
                let mut profile = source;
                profile.id = "local:default".into();
                profile.name = "Default shell".into();
                builtins.insert(0, profile);
            }
        }

        let mut ssh_template = Profile::new("ssh", "SSH connection").with_options(&SshOptions {
            host: String::new(),
            ..Default::default()
        });
        ssh_template.id = "ssh:template".into();
        ssh_template.is_builtin = true;
        ssh_template.is_template = true;
        ssh_template.weight = -1.0;
        ssh_template.icon = Some("ssh".into());
        builtins.push(ssh_template);
        builtins.extend(import_ssh_config());

        let mut serial_template = Profile::new("serial", "Serial connection").with_options(&SerialOptions::default());
        serial_template.id = "serial:template".into();
        serial_template.is_builtin = true;
        serial_template.is_template = true;
        serial_template.icon = Some("serial".into());
        builtins.push(serial_template);
        for port in &self.serial_ports {
            let mut profile = Profile::new("serial", port).with_options(&SerialOptions {
                port: Some(port.clone()),
                baudrate: Some(115200),
                ..Default::default()
            });
            profile.id = format!("serial:port-{}", slugify(port));
            profile.is_builtin = true;
            profile.icon = Some("serial".into());
            builtins.push(profile);
        }

        for (id, name, options) in [
            (
                "telnet:template",
                "Telnet session",
                TelnetOptions {
                    host: Some(String::new()),
                    port: Some(23),
                    ..Default::default()
                },
            ),
            (
                "socket:template",
                "Raw socket connection",
                TelnetOptions {
                    host: Some(String::new()),
                    port: Some(1234),
                    ..Default::default()
                },
            ),
        ] {
            let mut profile = Profile::new("telnet", name).with_options(&options);
            profile.id = id.into();
            profile.is_builtin = true;
            profile.is_template = true;
            profile.icon = Some("network".into());
            builtins.push(profile);
        }

        self.builtin = builtins;
    }

    pub fn all(&self, config: &Config) -> Vec<Profile> {
        let mut profiles = Vec::new();
        if config.terminal.show_builtin_profiles {
            profiles.extend(self.builtin.iter().cloned());
        }
        profiles.extend(config.profiles.iter().cloned());
        for group in &config.groups {
            collect_group_profiles(group, &mut profiles);
        }
        profiles.retain(|profile| {
            !config.profile_blacklist.iter().any(|blocked| blocked == &profile.id)
                && !config.plugin_blacklist.iter().any(|blocked| blocked == &profile.kind)
        });
        profiles
    }

    pub fn find(&self, config: &Config, id: &str) -> Option<Profile> {
        self.all(config).into_iter().find(|profile| profile.id == id)
    }

    pub fn groups(&self, config: &Config) -> Vec<ProfileGroup> {
        config.groups.clone()
    }

    /// Quick connect for `user@host:port` style queries.
    pub fn quick_connect(config: &Config, provider: &str, query: &str) -> Option<Profile> {
        let _ = config;
        match provider {
            "ssh" => {
                let (user, host, port) = parse_host_port(query, 22);
                let options = SshOptions {
                    host,
                    port,
                    user: user.unwrap_or_else(|| "root".into()),
                    ..Default::default()
                };
                let mut profile = Profile::new("ssh", query).with_options(&options);
                profile.icon = Some("ssh".into());
                Some(profile)
            }
            "telnet" => {
                let (_user, host, port) = parse_host_port(query, 23);
                let options = TelnetOptions {
                    host: Some(host),
                    port: Some(port),
                    input_mode: Some("readline".into()),
                    output_newlines: Some("crlf".into()),
                    ..Default::default()
                };
                let mut profile = Profile::new("telnet", query).with_options(&options);
                profile.icon = Some("network".into());
                Some(profile)
            }
            "serial" => {
                let (port, baudrate) = if let Some((port, baud)) = query.rsplit_once(['@', ':']) {
                    (port.to_string(), baud.parse().unwrap_or(115200))
                } else {
                    (query.to_string(), 115200)
                };
                let options = SerialOptions {
                    port: Some(port),
                    baudrate: Some(baudrate),
                    ..Default::default()
                };
                let mut profile = Profile::new("serial", query).with_options(&options);
                profile.icon = Some("serial".into());
                Some(profile)
            }
            _ => None,
        }
    }

    pub fn launch(&self, config: &mut Config, profile: &Profile) {
        if config.terminal.show_recent_profiles == 0 {
            config.recent_profiles.clear();
        } else {
            config
                .recent_profiles
                .retain(|recent| recent.id != profile.id);
            config.recent_profiles.insert(0, profile.to_recent());
            config.recent_profiles.truncate(config.terminal.show_recent_profiles);
        }
    }

    pub fn recent(&self, config: &Config) -> Vec<Profile> {
        config
            .recent_profiles
            .iter()
            .take(config.terminal.show_recent_profiles)
            .map(Profile::from_recent)
            .collect()
    }

    pub fn add_profile(config: &mut Config, profile: Profile) {
        if let Some(existing) = config.profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            config.profiles.push(profile);
        }
    }

    pub fn delete_profile(config: &mut Config, id: &str) {
        config.profiles.retain(|p| p.id != id);
        for group in &mut config.groups {
            remove_group_profile(group, id);
        }
        config.recent_profiles.retain(|p| p.id != id);
    }

    pub fn duplicate(profile: &Profile, name: &str, suffix: &str) -> Profile {
        let mut copy = profile.clone();
        copy.id = format!("{}:{}", profile.kind, random_id());
        copy.name = if suffix.is_empty() {
            name.to_string()
        } else {
            format!("{name} ({suffix})")
        };
        copy.is_builtin = false;
        copy.is_template = false;
        copy
    }
}

pub fn collect_group_profiles(group: &ProfileGroup, output: &mut Vec<Profile>) {
    output.extend(group.profiles.iter().cloned());
    // Nested groups are stored in a flat list with parentGroupId.
    let _ = group;
}

pub fn remove_group_profile(group: &mut ProfileGroup, id: &str) {
    group.profiles.retain(|p| p.id != id);
}

impl Config {
    /// Groups children of `parent` (flat storage with parentGroupId).
    pub fn child_groups(&self, parent: Option<&str>) -> Vec<&ProfileGroup> {
        self.groups
            .iter()
            .filter(|group| group.parent_group_id.as_deref() == parent)
            .collect()
    }
}

fn parse_host_port(query: &str, default_port: u16) -> (Option<String>, String, u16) {
    let mut rest = query.trim();
    let user = if let Some((user, host)) = rest.split_once('@') {
        rest = host;
        Some(user.to_string())
    } else {
        None
    };
    let (host, port) = if let Some(stripped) = rest.strip_prefix('[') {
        if let Some((host, tail)) = stripped.split_once(']') {
            let port = tail
                .strip_prefix(':')
                .and_then(|p| p.parse().ok())
                .unwrap_or(default_port);
            (host.to_string(), port)
        } else {
            (rest.to_string(), default_port)
        }
    } else if let Some((host, port)) = rest.rsplit_once(':') {
        match port.parse() {
            Ok(port) => (host.to_string(), port),
            Err(_) => (rest.to_string(), default_port),
        }
    } else {
        (rest.to_string(), default_port)
    };
    (user, host, port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quick_connect_targets() {
        let (user, host, port) = parse_host_port("root@example.com:2222", 22);
        assert_eq!(user.as_deref(), Some("root"));
        assert_eq!(host, "example.com");
        assert_eq!(port, 2222);

        let (_, host, port) = parse_host_port("[::1]:2200", 22);
        assert_eq!(host, "::1");
        assert_eq!(port, 2200);

        let (_, host, port) = parse_host_port("host", 23);
        assert_eq!(host, "host");
        assert_eq!(port, 23);
    }

    #[test]
    fn merges_profile_defaults_and_options() {
        let mut config = Config::default();
        config.profile_defaults.insert(
            "ssh".into(),
            serde_yaml::from_str("port: 2200\noptions: {}").unwrap(),
        );
        let profile = Profile::new("ssh", "Test").with_options(&SshOptions {
            host: "example.com".into(),
            port: 22,
            user: "me".into(),
            ..Default::default()
        });
        let typed = profile.typed_options(&config);
        match typed {
            TypedOptions::Ssh(options) => {
                assert_eq!(options.host, "example.com");
                assert_eq!(options.user, "me");
            }
            _ => panic!("wrong options"),
        }
    }

    #[test]
    fn quick_connect_builds_profiles() {
        let config = Config::default();
        let ssh = ProfilesService::quick_connect(&config, "ssh", "me@example.com:2222").unwrap();
        assert_eq!(ssh.kind, "ssh");
        match ssh.typed_options(&config) {
            TypedOptions::Ssh(options) => {
                assert_eq!(options.user, "me");
                assert_eq!(options.port, 2222);
            }
            _ => panic!("wrong options"),
        }

        let serial = ProfilesService::quick_connect(&config, "serial", "/dev/ttyUSB0@9600").unwrap();
        match serial.typed_options(&config) {
            TypedOptions::Serial(options) => {
                assert_eq!(options.port.as_deref(), Some("/dev/ttyUSB0"));
                assert_eq!(options.baudrate, Some(9600));
            }
            _ => panic!("wrong options"),
        }
    }

    #[test]
    fn profiles_round_trip_unknown_options() {
        let profile: Profile = serde_yaml::from_str(
            r#"
id: ssh:custom:test
type: ssh
name: Test
options:
  host: example.com
  pluginOption: 42
"#,
        )
        .unwrap();
        let yaml = serde_yaml::to_string(&profile).unwrap();
        assert!(yaml.contains("pluginOption: 42"));
    }

    #[test]
    fn default_shell_prefers_powershell_core() {
        let mut cmd = Profile::new("local", "CMD");
        cmd.id = "local:cmd".into();
        let mut core = Profile::new("local", "PowerShell Core");
        core.id = "local:powershell-core".into();
        let mut windows = Profile::new("local", "Windows PowerShell");
        windows.id = "local:powershell".into();

        assert_eq!(
            default_shell_source(&[cmd.clone(), core.clone(), windows.clone()])
                .map(|p| p.id.as_str()),
            Some("local:powershell-core")
        );
        assert_eq!(
            default_shell_source(&[cmd.clone(), windows.clone()]).map(|p| p.id.as_str()),
            Some("local:powershell")
        );
        assert_eq!(
            default_shell_source(std::slice::from_ref(&cmd)).map(|p| p.id.as_str()),
            Some("local:cmd")
        );
    }

    #[test]
    fn duplicate_gets_new_id() {
        let profile = Profile::new("local", "Shell");
        let copy = ProfilesService::duplicate(&profile, "Copy", "");
        assert_ne!(profile.id, copy.id);
        assert_eq!(copy.name, "Copy");
        assert!(!copy.is_builtin);
    }
}