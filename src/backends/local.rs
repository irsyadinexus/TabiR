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
    let cwd = resolve_cwd(requested_cwd.as_deref());

    let mut args = options.args.clone();
    let mut wsl_cd = false;
    if cwd.is_none() {
        if let Some(path) = requested_cwd.as_deref() {
            if is_wsl_command(&command) && path.starts_with('/') {
                // OSC 7 reports Linux paths from WSL shells. They cannot be
                // passed as a Windows process cwd, but wsl.exe accepts them
                // through --cd.
                args.push("--cd".into());
                args.push(path.to_string());
                wsl_cd = true;
            }
        }
    }
    if cwd.is_none() && !wsl_cd {
        args.extend(options.home_dir_args.iter().cloned());
    }

    let env = build_environment(options, config);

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
    Path::new(command)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("wsl.exe"))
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