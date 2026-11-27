//! Telnet and raw TCP socket sessions.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use crate::core::profiles::TelnetOptions;
use crate::terminal::processing::{InputProcessor, NewlineOptions};
use crate::terminal::session::{
    session_channel, SessionBackend, SessionHandle, SessionKind,
};

const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const GA: u8 = 249;
const SE: u8 = 240;

const OPT_ECHO: u8 = 1;
const OPT_SUPPRESS_GO_AHEAD: u8 = 3;
const OPT_TERMINAL_TYPE: u8 = 24;
const OPT_NAWS: u8 = 31;

struct TelnetProtocol {
    active: bool,
    pending: Vec<u8>,
    requested: HashSet<u8>,
    remote_echo: bool,
}

impl TelnetProtocol {
    fn new() -> Self {
        Self {
            active: false,
            pending: Vec::new(),
            requested: HashSet::new(),
            remote_echo: false,
        }
    }

    fn process(
        &mut self,
        data: &[u8],
        writer: &Arc<Mutex<TcpStream>>,
        size: &Arc<Mutex<(u16, u16)>>,
    ) -> Vec<u8> {
        self.pending.extend_from_slice(data);
        let mut output = Vec::with_capacity(data.len());
        let mut index = 0;
        while index < self.pending.len() {
            let byte = self.pending[index];
            if byte != IAC {
                output.push(byte);
                index += 1;
                continue;
            }
            if !self.active {
                self.active = true;
                self.requested.insert(OPT_SUPPRESS_GO_AHEAD);
                emit(writer, DO, OPT_SUPPRESS_GO_AHEAD);
                emit(writer, WILL, OPT_TERMINAL_TYPE);
                emit(writer, WILL, OPT_NAWS);
            }
            if index + 1 >= self.pending.len() {
                break;
            }
            let command = self.pending[index + 1];
            match command {
                IAC => {
                    output.push(IAC);
                    index += 2;
                }
                WILL | WONT | DONT | DO => {
                    if index + 2 >= self.pending.len() {
                        break;
                    }
                    let option = self.pending[index + 2];
                    self.handle_negotiation(command, option, writer, size);
                    index += 3;
                }
                SB => {
                    // IAC SB <option> <value...> IAC SE
                    if index + 2 >= self.pending.len() {
                        break;
                    }
                    let option = self.pending[index + 2];
                    let mut end = index + 3;
                    let mut found = None;
                    while end + 1 < self.pending.len() {
                        if self.pending[end] == IAC && self.pending[end + 1] == SE {
                            found = Some(end);
                            break;
                        }
                        end += 1;
                    }
                    let Some(end) = found else {
                        break;
                    };
                    let value = &self.pending[index + 3..end];
                    if option == OPT_TERMINAL_TYPE && value.first() == Some(&1) {
                        emit_sub(writer, OPT_TERMINAL_TYPE, b"\x00XTERM-256COLOR");
                    }
                    index = end + 2;
                }
                GA => index += 2,
                _ => index += 2,
            }
        }
        self.pending.drain(..index);
        output
    }

    fn handle_negotiation(
        &mut self,
        command: u8,
        option: u8,
        writer: &Arc<Mutex<TcpStream>>,
        size: &Arc<Mutex<(u16, u16)>>,
    ) {
        if matches!(command, WILL | WONT | DONT) && self.requested.remove(&option) {
            return;
        }
        match command {
            WILL => match option {
                OPT_SUPPRESS_GO_AHEAD | OPT_ECHO => {
                    emit(writer, DO, option);
                    if option == OPT_ECHO {
                        self.remote_echo = true;
                    }
                }
                _ => emit(writer, DONT, option),
            },
            DO => match option {
                OPT_NAWS => {
                    emit(writer, WILL, option);
                    send_naws(writer, size);
                }
                OPT_ECHO => {
                    emit(writer, WILL, option);
                }
                OPT_TERMINAL_TYPE => {
                    emit(writer, WILL, option);
                }
                _ => emit(writer, WONT, option),
            },
            DONT => emit(writer, WONT, option),
            WONT => {
                if option == OPT_ECHO {
                    self.remote_echo = false;
                    emit(writer, DONT, option);
                } else {
                    emit(writer, DONT, option);
                }
            }
            _ => {}
        }
    }
}

fn emit(writer: &Arc<Mutex<TcpStream>>, command: u8, option: u8) {
    if let Ok(mut writer) = writer.lock() {
        let _ = writer.write_all(&[IAC, command, option]);
    }
}

fn emit_sub(writer: &Arc<Mutex<TcpStream>>, option: u8, value: &[u8]) {
    if let Ok(mut writer) = writer.lock() {
        let mut bytes = vec![IAC, SB, option];
        bytes.extend_from_slice(value);
        bytes.extend_from_slice(&[IAC, SE]);
        let _ = writer.write_all(&bytes);
    }
}

fn send_naws(writer: &Arc<Mutex<TcpStream>>, size: &Arc<Mutex<(u16, u16)>>) {
    let (columns, rows) = size.lock().map(|size| *size).unwrap_or((80, 24));
    let value = [
        (columns >> 8) as u8,
        (columns & 0xff) as u8,
        (rows >> 8) as u8,
        (rows & 0xff) as u8,
    ];
    emit_sub(writer, OPT_NAWS, &value);
}

struct TelnetBackend {
    writer: Arc<Mutex<TcpStream>>,
    size: Arc<Mutex<(u16, u16)>>,
    negotiated: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    open: bool,
}

impl SessionBackend for TelnetBackend {
    fn write(&mut self, data: &[u8]) -> std::io::Result<()> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::Other, "socket poisoned"))?;
        writer.write_all(data)?;
        writer.flush()
    }

    fn resize(&mut self, columns: u16, rows: u16) {
        if let Ok(mut size) = self.size.lock() {
            *size = (columns, rows);
        }
        if self.negotiated.load(Ordering::Relaxed) {
            send_naws(&self.writer, &self.size);
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.closed.store(true, Ordering::Relaxed);
        if let Ok(writer) = self.writer.lock() {
            let _ = writer.shutdown(std::net::Shutdown::Both);
        }
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

pub fn spawn(options: &TelnetOptions, columns: u16, rows: u16) -> Result<SessionHandle> {
    let host = options
        .host
        .as_deref()
        .filter(|host| !host.trim().is_empty())
        .context("Telnet profile has no host")?;
    let port = options.port.unwrap_or(23);

    let mut last_error = None;
    let mut stream = None;
    let addresses = (host, port)
        .to_socket_addrs()
        .with_context(|| format!("Could not resolve {host}:{port}"))?;
    for address in addresses {
        match TcpStream::connect_timeout(&address, Duration::from_secs(10)) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(err) => last_error = Some(err),
        }
    }
    let stream = match stream {
        Some(stream) => stream,
        None => bail!(
            "Could not connect to {host}:{port}: {}",
            last_error
                .map(|err| err.to_string())
                .unwrap_or_else(|| "no addresses".into())
        ),
    };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(150)));

    let writer = Arc::new(Mutex::new(
        stream.try_clone().context("Could not clone socket")?,
    ));
    let size = Arc::new(Mutex::new((columns.max(2), rows.max(1))));
    let negotiated = Arc::new(AtomicBool::new(false));
    let closed = Arc::new(AtomicBool::new(false));

    let (emitter, rx) = session_channel();
    {
        let emitter = emitter.clone();
        let writer = writer.clone();
        let size = size.clone();
        let negotiated = negotiated.clone();
        let closed = closed.clone();
        let mut reader = stream;
        thread::Builder::new()
            .name("tabir-telnet-reader".into())
            .spawn(move || {
                let mut protocol = TelnetProtocol::new();
                let mut buffer = vec![0u8; 16 * 1024];
                loop {
                    if closed.load(Ordering::Relaxed) {
                        break;
                    }
                    match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(count) => {
                            if protocol.active {
                                negotiated.store(true, Ordering::Relaxed);
                            }
                            let output = protocol.process(&buffer[..count], &writer, &size);
                            if protocol.active {
                                negotiated.store(true, Ordering::Relaxed);
                            }
                            emitter.data(&output);
                        }
                        Err(err)
                            if matches!(
                                err.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) =>
                        {
                            continue;
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                emitter.closed(None);
            })
            .expect("spawn telnet reader");
    }

    let backend = TelnetBackend {
        writer,
        size: size.clone(),
        negotiated,
        closed,
        open: true,
    };
    let mut session = SessionHandle::new(
        SessionKind::Telnet,
        Box::new(backend),
        rx,
        InputProcessor::new(options.input.backspace.clone()),
        NewlineOptions {
            input_mode: options.input_mode.clone(),
            output_mode: options.output_mode.clone(),
            input_newlines: options.input_newlines.clone(),
            output_newlines: options.output_newlines.clone(),
        },
        &options.scripts,
        Vec::new(),
    );
    session.service_messages.push(format!("Connected to {host}:{port}"));
    session.execute_unconditional_scripts();
    Ok(session)
}