//! SSH sessions.
//!
//! Tabby's Electron build embeds a native SSH implementation. The Rust port
//! drives the system OpenSSH client inside a PTY, which keeps interactive
//! password, keyboard-interactive, host-key and agent authentication, jump
//! hosts and port forwarding working without reimplementing the protocol.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Result};

use crate::core::config::Config;
use crate::core::profiles::{Profile, SshOptions, TypedOptions};
use crate::core::util::{find_in_path, home_dir, merge_env, shell_single_quote};
use crate::terminal::processing::{InputProcessor, NewlineOptions};
use crate::terminal::session::{SessionHandle, SessionKind};

use super::find_config_profile;
use super::local::spawn_pty;

pub fn spawn(
    options: &SshOptions,
    config: &Config,
    columns: u16,
    rows: u16,
    profile: &Profile,
) -> Result<SessionHandle> {
    if options.host.trim().is_empty() {
        bail!("SSH profile {:?} has no host", profile.name);
    }

    let mut messages = Vec::new();
    let mut args: Vec<String> = Vec::new();

    args.push("-p".into());
    args.push(options.port.to_string());

    if !options.user.is_empty() {
        args.push("-l".into());
        args.push(options.user.clone());
    }

    if options.keepalive_interval > 0 {
        args.push("-o".into());
        args.push(format!(
            "ServerAliveInterval={}",
            (options.keepalive_interval / 1000).max(1)
        ));
        args.push("-o".into());
        args.push(format!("ServerAliveCountMax={}", options.keepalive_count_max));
    }
    if let Some(timeout) = options.ready_timeout {
        args.push("-o".into());
        args.push(format!("ConnectTimeout={}", (timeout / 1000).max(1)));
    }

    for key in &options.private_keys {
        if !key.trim().is_empty() {
            args.push("-i".into());
            args.push(key.clone());
        }
    }

    if let Some(jump) = &options.jump_host {
        if !jump.trim().is_empty() {
            let target = find_config_profile(config, jump)
                .and_then(|profile| match profile.typed_options(config) {
                    TypedOptions::Ssh(jump_options) => Some(format!(
                        "{}@{}:{}",
                        jump_options.user, jump_options.host, jump_options.port
                    )),
                    _ => None,
                })
                .unwrap_or_else(|| jump.clone());
            args.push("-J".into());
            args.push(target);
        }
    }

    if options.agent_forward {
        args.push("-A".into());
    }
    if options.x11 {
        args.push("-X".into());
    }

    if let Some(command) = &options.proxy_command {
        if !command.trim().is_empty() {
            args.push("-o".into());
            args.push(format!("ProxyCommand={command}"));
        }
    }
    if let (Some(host), Some(port)) = (&options.socks_proxy_host, options.socks_proxy_port) {
        args.push("-o".into());
        args.push(format!("ProxyCommand=nc -x {host}:{port} %h %p"));
    }
    if let (Some(host), Some(port)) = (&options.http_proxy_host, options.http_proxy_port) {
        args.push("-o".into());
        args.push(format!("ProxyCommand=nc -X connect -x {host}:{port} %h %p"));
    }

    if !options.algorithms.hmac.is_empty() {
        args.push("-o".into());
        args.push(format!("MACs={}", options.algorithms.hmac.join(",")));
    }
    if !options.algorithms.kex.is_empty() {
        args.push("-o".into());
        args.push(format!("KexAlgorithms={}", options.algorithms.kex.join(",")));
    }
    if !options.algorithms.cipher.is_empty() {
        args.push("-o".into());
        args.push(format!("Ciphers={}", options.algorithms.cipher.join(",")));
    }
    if !options.algorithms.server_host_key.is_empty() {
        args.push("-o".into());
        args.push(format!(
            "HostKeyAlgorithms={}",
            options.algorithms.server_host_key.join(",")
        ));
    }
    if !options.algorithms.compression.is_empty() {
        args.push("-o".into());
        args.push(format!(
            "Compression={}",
            &options.algorithms.compression[0]
        ));
    }

    for port in &options.forwarded_ports {
        match port.kind.as_str() {
            "Remote" => {
                args.push("-R".into());
                args.push(forward_spec(port, true));
            }
            "Dynamic" => {
                args.push("-D".into());
                let host = if port.host.is_empty() { "localhost" } else { &port.host };
                args.push(format!("{host}:{}", port.port));
            }
            _ => {
                args.push("-L".into());
                args.push(forward_spec(port, false));
            }
        }
    }
    if !options.forwarded_ports.is_empty() {
        args.push("-o".into());
        args.push("ExitOnForwardFailure=yes".into());
    }

    let target = if options.user.is_empty() {
        options.host.clone()
    } else {
        format!("{}@{}", options.user, options.host)
    };
    messages.push(format!("Connecting to {target}:{}", options.port));
    args.push(options.host.clone());

    let mut program = "ssh".to_string();
    let mut prompt_password = None;
    if let Some(password) = options.password.as_ref().filter(|password| !password.is_empty()) {
        if let Some(sshpass) = find_in_path("sshpass") {
            let mut wrapped = vec![
                "-p".to_string(),
                password.clone(),
                "ssh".to_string(),
            ];
            wrapped.extend(args);
            program = sshpass.to_string_lossy().into_owned();
            args = wrapped;
            messages.push("Using sshpass for the saved password".into());
        } else {
            prompt_password = Some(password.clone());
            messages.push("Using the saved password at the OpenSSH prompt".into());
        }
    }

    let mut env: BTreeMap<String, String> = std::env::vars_os()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect();
    merge_env(
        &mut env,
        [
            (
                "TERM".to_string(),
                options
                    .term
                    .clone()
                    .unwrap_or_else(|| "xterm-256color".into()),
            ),
            ("COLORTERM".to_string(), "truecolor".to_string()),
            ("TERM_PROGRAM".to_string(), "TabiR".to_string()),
            ("TERM_PROGRAM_VERSION".to_string(), env!("CARGO_PKG_VERSION").to_string()),
        ],
    );

    let cwd = home_dir();
    let cwd = cwd.is_dir().then_some(cwd);
    let initial_input = options
        .cwd
        .as_ref()
        .filter(|cwd| !cwd.is_empty())
        .map(|cwd| {
            format!(" cd -- {}\n", shell_single_quote(cwd)).into_bytes()
        })
        .unwrap_or_default();

    let (backend, rx) = spawn_pty(
        &program,
        &args,
        &env,
        cwd.as_deref().map(Path::new),
        columns,
        rows,
    )?;

    let mut session = SessionHandle::new(
        SessionKind::Ssh,
        backend,
        rx,
        InputProcessor::new(options.input.backspace.clone()),
        NewlineOptions::default(),
        &options.scripts,
        initial_input,
    );
    if let Some(password) = prompt_password {
        session.set_saved_password(password);
    }
    session.service_messages.extend(messages);
    session.execute_unconditional_scripts();
    Ok(session)
}

fn forward_spec(port: &crate::core::profiles::ForwardedPort, _remote: bool) -> String {
    let bind = if port.host.is_empty() { "localhost" } else { &port.host };
    if port.target_address.is_empty() {
        format!("{}:{}", bind, port.port)
    } else {
        format!(
            "{}:{}:{}:{}",
            bind, port.port, port.target_address, port.target_port
        )
    }
}

/// Exposed for the SFTP panel: build the command used to copy files.
pub fn sftp_command(options: &SshOptions) -> (String, Vec<String>) {
    let mut args = vec!["-P".to_string(), options.port.to_string()];
    if !options.user.is_empty() {
        args.push("-o".to_string());
        args.push(format!("User={}", options.user));
    }
    for key in &options.private_keys {
        args.push("-i".to_string());
        args.push(key.clone());
    }
    args.push(options.host.clone());
    ("sftp".to_string(), args)
}