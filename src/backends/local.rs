//! Local shells through a portable PTY.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::thread;

use anyhow::{Context, Result};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

use crate::core::config::Config;
use crate::core::profiles::LocalOptions;
use crate::core::util::{expand_tilde, home_dir, merge_env, substitute_env};
use crate::terminal::processing::{InputProcessor, NewlineOptions};
use crate::terminal::session::{
    session_channel, BackendEvent, SessionBackend, SessionHandle, SessionKind,
};

pub struct LocalBackend {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    open: bool,
}

impl SessionBackend for LocalBackend {
    fn write(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.writer.write_all(data)?;
        self.writer.flush()
    }

    fn resize(&mut self, columns: u16, rows: u16) {
        let _ = self.master.resize(PtySize {
            rows,
            cols: columns,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    fn close(&mut self) {
        if self.open {
            self.open = false;
            let _ = self.child.kill();
        }
    }

    fn is_open(&self) -> bool {
        self.open
    }

    fn pid(&self) -> Option<u32> {
        self.child.process_id()
    }

    fn cwd(&self) -> Option<PathBuf> {
        self.child.process_id().and_then(process_cwd)
    }
}

/// Spawn an arbitrary program inside a PTY.
pub fn spawn_pty(
    program: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    cwd: Option<&Path>,
    columns: u16,
    rows: u16,
) -> Result<(Box<dyn SessionBackend>, Receiver<BackendEvent>)> {
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: rows.max(1),
            cols: columns.max(2),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|err| anyhow::anyhow!("Could not open a PTY: {err}"))?;

    let mut command = CommandBuilder::new(program);
    command.args(args);
    if let Some(cwd) = cwd {
        command.cwd(cwd);
    }
    command.env_clear();
    for (key, value) in env {
        if !key.is_empty() {
            command.env(key, value);
        }
    }

    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|err| anyhow::anyhow!("Could not start {program}: {err}"))?;
    drop(pair.slave);

    let reader = pair
        .master
        .try_clone_reader()
        .context("Could not read from the PTY")?;
    let writer = pair.master.take_writer().context("Could not write to the PTY")?;

    let (emitter, rx) = session_channel();
    {
        let emitter = emitter.clone();
        let mut reader = reader;
        thread::Builder::new()
            .name("tabir-pty-reader".into())
            .spawn(move || {
                let mut buffer = vec![0u8; 32 * 1024];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(count) => emitter.data(&buffer[..count]),
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                emitter.closed(None);
            })
            .expect("spawn reader thread");
    }

    let backend = LocalBackend { master: pair.master, writer, child, open: true };
    Ok((Box::new(backend), rx))
}

pub fn spawn(
    options: &LocalOptions,
    config: &Config,
    columns: u16,
    rows: u16,
    inherited_cwd: Option<&Path>,
) -> Result<SessionHandle> {
    let command = if options.command.trim().is_empty() {
        if cfg!(windows) {
            "cmd.exe".to_string()
        } else {
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
        }
    } else {
        options.command.clone()
    };

    let requested_cwd = options
        .cwd
        .as_deref()
        .map(expand_tilde)
        .or_else(|| inherited_cwd.map(|path| path.to_string_lossy().into_owned()));
    let wsl_cd_path = wsl_cd_path(&command, requested_cwd.as_deref());
    let cwd = if wsl_cd_path.is_some() {
        None
    } else {
        resolve_cwd(requested_cwd.as_deref())
    };

    let mut args = options.args.clone();
    if let Some(path) = wsl_cd_path {
        // OSC 7 reports Linux paths from WSL shells. They cannot be passed as
        // a Windows process cwd, but wsl.exe accepts them through --cd.
        args.push("--cd".into());
        args.push(path.to_string());
    } else if cwd.is_none() {
        args.extend(options.home_dir_args.iter().cloned());
    }
    inject_powershell_cwd_hook(&command, &mut args);

    let mut env = build_environment(options, config);
    if is_wsl_command(&command) {
        add_wsl_prompt_hook(&mut env);
    }

    let (backend, rx) = spawn_pty(
        &command,
        &args,
        &env,
        cwd.as_deref(),
        options.width.unwrap_or(columns),
        options.height.unwrap_or(rows),
    )?;

    let mut session = SessionHandle::new(
        SessionKind::Local,
        backend,
        rx,
        InputProcessor::new(options.input.backspace.clone()),
        NewlineOptions::default(),
        &options.scripts,
        Vec::new(),
    );
    session.execute_unconditional_scripts();
    Ok(session)
}

fn resolve_cwd(value: Option<&str>) -> Option<PathBuf> {
    if let Some(value) = value {
        let path = PathBuf::from(expand_tilde(value));
        if path.is_dir() {
            return Some(path);
        }
        log::warn!("Ignoring invalid working directory {path:?}");
    }
    let home = home_dir();
    home.is_dir().then_some(home)
}

fn is_wsl_command(command: &str) -> bool {
    let name = command
        .trim()
        .trim_matches('"')
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("");
    name.eq_ignore_ascii_case("wsl.exe")
}

fn wsl_cd_path<'a>(command: &str, requested: Option<&'a str>) -> Option<&'a str> {
    requested.filter(|path| is_wsl_command(command) && path.starts_with('/'))
}

const POWERSHELL_CWD_HOOK: &str = r#"$global:__tabir_prompt = $function:prompt; function global:prompt { try { $p = (Get-Location).ProviderPath; if ($p) { $u = [Uri]::new($p); [Console]::Write([char]27 + ']7;' + $u.AbsoluteUri + [char]7) } } catch {}; if ($global:__tabir_prompt) { & $global:__tabir_prompt } }"#;
const WSL_PROMPT_HOOK: &str = r#"printf '\033]7;file://localhost%s\a' "$PWD""#;

fn is_powershell_command(command: &str) -> bool {
    let name = command
        .trim()
        .trim_matches('"')
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("");
    name.eq_ignore_ascii_case("pwsh.exe")
        || name.eq_ignore_ascii_case("pwsh")
        || name.eq_ignore_ascii_case("powershell.exe")
        || name.eq_ignore_ascii_case("powershell")
}

fn inject_powershell_cwd_hook(command: &str, args: &mut Vec<String>) {
    if !is_powershell_command(command) {
        return;
    }
    let has_command = args.iter().any(|arg| {
        matches!(
            arg.to_ascii_lowercase().as_str(),
            "-command" | "-c" | "-encodedcommand" | "-file" | "-f"
        )
    });
    if has_command {
        return;
    }
    args.push("-NoExit".into());
    args.push("-Command".into());
    args.push(POWERSHELL_CWD_HOOK.into());
}

fn add_wsl_prompt_hook(env: &mut BTreeMap<String, String>) {
    env.entry("PROMPT_COMMAND".into())
        .or_insert_with(|| WSL_PROMPT_HOOK.into());
    let mut entries: Vec<String> = env
        .get("WSLENV")
        .map(|value| {
            value
                .split(':')
                .filter(|entry| !entry.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if !entries
        .iter()
        .any(|entry| entry.split('/').next() == Some("PROMPT_COMMAND"))
    {
        entries.push("PROMPT_COMMAND".into());
    }
    env.insert("WSLENV".into(), entries.join(":"));
}

#[cfg(target_os = "linux")]
fn process_cwd(pid: u32) -> Option<PathBuf> {
    let path = std::fs::read_link(format!("/proc/{pid}/cwd")).ok()?;
    path.is_dir().then_some(path)
}

#[cfg(windows)]
fn process_cwd(pid: u32) -> Option<PathBuf> {
    use std::ffi::c_void;
    use std::mem::size_of;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
    };
    use windows_sys::Wdk::System::Threading::{
        NtQueryInformationProcess, ProcessBasicInformation,
    };

    #[repr(C)]
    struct BasicInformation {
        exit_status: i32,
        peb_base_address: *mut c_void,
        affinity_mask: usize,
        base_priority: i32,
        unique_process_id: usize,
        inherited_from_unique_process_id: usize,
    }

    #[repr(C)]
    struct PebPrefix {
        reserved1: [u8; 2],
        being_debugged: u8,
        reserved2: [u8; 1],
        reserved3: [*mut c_void; 2],
        ldr: *mut c_void,
        process_parameters: *mut c_void,
    }

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *mut u16,
    }

    #[repr(C)]
    struct CurDir {
        dos_path: UnicodeString,
        handle: HANDLE,
    }

    #[repr(C)]
    struct ProcessParametersPrefix {
        maximum_length: u32,
        length: u32,
        flags: u32,
        debug_flags: u32,
        console_handle: HANDLE,
        console_flags: u32,
        padding: u32,
        standard_input: HANDLE,
        standard_output: HANDLE,
        standard_error: HANDLE,
        current_directory: CurDir,
    }

    unsafe fn read_memory(
        process: HANDLE,
        address: *const c_void,
        buffer: *mut c_void,
        size: usize,
    ) -> bool {
        let mut read = 0usize;
        unsafe {
            ReadProcessMemory(process, address, buffer, size, &mut read) != 0 && read == size
        }
    }

    unsafe fn query(handle: HANDLE) -> Option<PathBuf> {
        let mut info: BasicInformation = unsafe { std::mem::zeroed() };
        let mut returned = 0u32;
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                ProcessBasicInformation,
                &mut info as *mut BasicInformation as *mut c_void,
                size_of::<BasicInformation>() as u32,
                &mut returned,
            )
        };
        if status < 0 || info.peb_base_address.is_null() {
            return None;
        }

        let mut peb: PebPrefix = unsafe { std::mem::zeroed() };
        if !unsafe {
            read_memory(
                handle,
                info.peb_base_address.cast(),
                &mut peb as *mut PebPrefix as *mut c_void,
                size_of::<PebPrefix>(),
            )
        } || peb.process_parameters.is_null()
        {
            return None;
        }

        let mut parameters: ProcessParametersPrefix = unsafe { std::mem::zeroed() };
        if !unsafe {
            read_memory(
                handle,
                peb.process_parameters,
                &mut parameters as *mut ProcessParametersPrefix as *mut c_void,
                size_of::<ProcessParametersPrefix>(),
            )
        } {
            return None;
        }

        let string = parameters.current_directory.dos_path;
        let length = string.length as usize;
        if length == 0 || length > 32 * 1024 || length % 2 != 0 || string.buffer.is_null() {
            return None;
        }
        let mut utf16 = vec![0u16; length / 2];
        if !unsafe {
            read_memory(
                handle,
                string.buffer.cast(),
                utf16.as_mut_ptr().cast(),
                length,
            )
        } {
            return None;
        }
        let path = PathBuf::from(String::from_utf16_lossy(&utf16));
        path.is_dir().then_some(path)
    }

    unsafe {
        let handle = OpenProcess(
            PROCESS_QUERY_INFORMATION | PROCESS_VM_READ,
            0,
            pid,
        );
        if handle == 0 {
            return None;
        }
        let result = unsafe { query(handle) };
        unsafe {
            CloseHandle(handle);
        }
        result
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn process_cwd(_pid: u32) -> Option<PathBuf> {
    None
}

pub fn build_environment(
    options: &LocalOptions,
    config: &Config,
) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(key, value)| {
            Some((key.to_string_lossy().into_owned(), value.to_string_lossy().into_owned()))
        })
        .collect();
    let base = env.clone();

    let mut additions = BTreeMap::new();
    for (key, value) in &config.terminal.environment {
        additions.insert(key.clone(), substitute_env(value, &base));
    }
    merge_env(&mut env, additions);

    let mut profile_env = BTreeMap::new();
    for (key, value) in &options.env {
        profile_env.insert(key.clone(), substitute_env(value, &base));
    }
    merge_env(&mut env, profile_env);

    env.retain(|key, _| !key.is_empty());
    merge_env(
        &mut env,
        [
            ("TERM".to_string(), "xterm-256color".to_string()),
            ("COLORTERM".to_string(), "truecolor".to_string()),
            ("TERM_PROGRAM".to_string(), "TabiR".to_string()),
            ("TERM_PROGRAM_VERSION".to_string(), env!("CARGO_PKG_VERSION").to_string()),
        ],
    );

    if cfg!(windows) {
        // ConPTY and many runtimes expect these to exist.
        if !env.keys().any(|key| key.eq_ignore_ascii_case("SYSTEMROOT")) {
            if let Some(value) = std::env::var_os("SystemRoot") {
                env.insert("SystemRoot".into(), value.to_string_lossy().into_owned());
            }
        }
    }
    env
}
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn injects_powershell_cwd_hook_without_clobbering_custom_commands() {
        let mut args = vec!["-nologo".to_string()];
        inject_powershell_cwd_hook(r"C:\Program Files\PowerShell\7\pwsh.exe", &mut args);
        assert!(args.iter().any(|arg| arg == "-NoExit"));
        assert!(args.iter().any(|arg| arg == "-Command"));
        assert!(args.iter().any(|arg| arg.contains("]7;")));

        let mut custom = vec!["-NoProfile".to_string(), "-Command".to_string(), "Get-Date".into()];
        let before = custom.clone();
        inject_powershell_cwd_hook("powershell.exe", &mut custom);
        assert_eq!(custom, before);
    }

    #[test]
    fn wsl_prompt_hook_is_passed_through() {
        let mut env = BTreeMap::new();
        add_wsl_prompt_hook(&mut env);
        assert!(env["PROMPT_COMMAND"].contains("]7;"));
        assert_eq!(env["WSLENV"], "PROMPT_COMMAND");
    }

    #[test]
    fn wsl_paths_use_cd_instead_of_windows_cwd() {
        assert_eq!(
            wsl_cd_path(r"C:\Windows\System32\wsl.exe", Some("/home/me")),
            Some("/home/me")
        );
        assert_eq!(
            wsl_cd_path("wsl.exe", Some(r"C:\Users\me")),
            None
        );
        assert_eq!(wsl_cd_path("cmd.exe", Some("/home/me")), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wsl_spawn_passes_linux_cwd_via_cd() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("tabir-wsl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("wsl.exe");
        let args_file = dir.join("args");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\n",
                args_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let options = LocalOptions {
            command: script.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let session = spawn(&options, &Config::default(), 80, 24, Some(Path::new("/tmp")));
        for _ in 0..100 {
            if args_file.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let got = std::fs::read_to_string(&args_file).unwrap_or_default();
        drop(session);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got, "--cd\n/tmp\n");
    }

    #[test]
    fn process_cwd_reads_a_child_directory() {
        let mut child = Command::new("sh")
            .args(["-c", "sleep 10"])
            .current_dir("/tmp")
            .spawn()
            .expect("spawn child");
        let cwd = process_cwd(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(cwd, Some(PathBuf::from("/tmp")));
    }
}
