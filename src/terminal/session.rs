//! Sessions: the process/connection side of a terminal pane.

use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

use crate::core::profiles::LoginScript;

use super::processing::{
    InputProcessor, LoginScriptProcessor, NewlineOptions, StreamProcessor,
};

const OUTPUT_QUEUE: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    Local,
    Ssh,
    Serial,
    Telnet,
}

impl SessionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionKind::Local => "local",
            SessionKind::Ssh => "ssh",
            SessionKind::Serial => "serial",
            SessionKind::Telnet => "telnet",
        }
    }
}

#[derive(Debug)]
pub enum BackendEvent {
    Data(Vec<u8>),
    Closed(Option<i32>),
    ServiceMessage(String),
}

#[derive(Debug)]
pub enum SessionEvent {
    Closed(Option<i32>),
    ServiceMessage(String),
    Error(String),
}

#[derive(Clone)]
pub struct SessionEmitter {
    tx: SyncSender<BackendEvent>,
}

impl SessionEmitter {
    pub fn data(&self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let _ = self.tx.send(BackendEvent::Data(data.to_vec()));
    }

    pub fn closed(&self, code: Option<i32>) {
        let _ = self.tx.send(BackendEvent::Closed(code));
    }

    pub fn service(&self, message: impl Into<String>) {
        let _ = self.tx.send(BackendEvent::ServiceMessage(message.into()));
    }
}

pub fn session_channel() -> (SessionEmitter, Receiver<BackendEvent>) {
    let (tx, rx) = sync_channel(OUTPUT_QUEUE);
    (SessionEmitter { tx }, rx)
}

pub trait SessionBackend: Send {
    fn write(&mut self, data: &[u8]) -> io::Result<()>;
    fn resize(&mut self, columns: u16, rows: u16);
    fn close(&mut self);
    fn is_open(&self) -> bool;
    fn pid(&self) -> Option<u32> {
        None
    }
    fn cwd(&self) -> Option<PathBuf> {
        None
    }
}

pub struct SessionHandle {
    pub kind: SessionKind,
    backend: Option<Box<dyn SessionBackend>>,
    rx: Receiver<BackendEvent>,
    input: InputProcessor,
    stream: StreamProcessor,
    scripts: LoginScriptProcessor,
    initial_input: Vec<u8>,
    sent_initial: bool,
    pending_terminal_output: Vec<u8>,
    saved_password: Option<String>,
    password_prompt_tail: Vec<u8>,
    pub open: bool,
    pub exit_code: Option<i32>,
    pub service_messages: Vec<String>,
    pub started_at: Instant,
    pub last_output_at: Instant,
    pub total_output: u64,
}

impl SessionHandle {
    pub fn new(
        kind: SessionKind,
        backend: Box<dyn SessionBackend>,
        rx: Receiver<BackendEvent>,
        input: InputProcessor,
        newlines: NewlineOptions,
        scripts: &[LoginScript],
        initial_input: Vec<u8>,
    ) -> Self {
        let now = Instant::now();
        Self {
            kind,
            backend: Some(backend),
            rx,
            input,
            stream: StreamProcessor::new(newlines),
            scripts: LoginScriptProcessor::new(scripts),
            initial_input,
            sent_initial: false,
            pending_terminal_output: Vec::new(),
            saved_password: None,
            password_prompt_tail: Vec::new(),
            open: true,
            exit_code: None,
            service_messages: Vec::new(),
            started_at: now,
            last_output_at: now,
            total_output: 0,
        }
    }

    /// Send terminal input through the middleware stack.
    pub fn send(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let data = self.input.process(data);
        let processed = self.stream.input(&data);
        self.pending_terminal_output.extend(processed.to_terminal);
        if !processed.to_session.is_empty() {
            self.write_raw(&processed.to_session);
        }
    }

    fn write_raw(&mut self, data: &[u8]) {
        let Some(backend) = self.backend.as_mut() else {
            return;
        };
        if let Err(err) = backend.write(data) {
            self.service_messages.push(format!("Could not write to session: {err}"));
            self.open = false;
        }
    }

    /// Send a raw byte sequence, bypassing input processing (for replies to
    /// terminal queries).
    pub fn write_reply(&mut self, data: &[u8]) {
        self.write_raw(data);
    }

    /// Supply the saved SSH password to answer OpenSSH's first password
    /// prompt. `sshpass` is unavailable on most Windows installations, and
    /// this also avoids putting the password on a process command line.
    pub fn set_saved_password(&mut self, password: String) {
        if !password.is_empty() {
            self.saved_password = Some(password);
        }
    }

    fn answer_saved_password(&mut self, output: &[u8]) -> bool {
        let Some(password) = self.saved_password.clone() else {
            self.password_prompt_tail.clear();
            return false;
        };
        self.password_prompt_tail.extend_from_slice(output);
        let text = String::from_utf8_lossy(&self.password_prompt_tail).to_ascii_lowercase();
        if text.contains("password:") || text.contains("password for ") {
            self.saved_password = None;
            self.password_prompt_tail.clear();
            self.write_raw(password.as_bytes());
            self.write_raw(b"\r");
            return true;
        }
        if self.password_prompt_tail.len() > 256 {
            let excess = self.password_prompt_tail.len() - 256;
            self.password_prompt_tail.drain(..excess);
        }
        false
    }

    /// Drain session output and connection events.
    pub fn poll_output(&mut self) -> (Vec<u8>, Vec<SessionEvent>) {
        let mut output = std::mem::take(&mut self.pending_terminal_output);
        let mut events = Vec::new();
        let mut saw_data = false;
        loop {
            match self.rx.try_recv() {
                Ok(BackendEvent::Data(data)) => {
                    saw_data = true;
                    self.total_output += data.len() as u64;
                    self.last_output_at = Instant::now();
                    for reply in self.scripts.on_output(&data) {
                        self.write_raw(&reply);
                    }
                    output.extend(self.stream.output(&data));
                }
                Ok(BackendEvent::Closed(code)) => {
                    if self.open {
                        self.open = false;
                        self.exit_code = code;
                        events.push(SessionEvent::Closed(code));
                    }
                }
                Ok(BackendEvent::ServiceMessage(message)) => {
                    self.service_messages.push(message.clone());
                    events.push(SessionEvent::ServiceMessage(message));
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.open {
                        self.open = false;
                        events.push(SessionEvent::Closed(self.exit_code));
                    }
                    break;
                }
            }
        }

        let password_answered = self.answer_saved_password(&output);
        if !self.sent_initial && !self.initial_input.is_empty() {
            // Wait for a password prompt before sending shell commands; send
            // immediately for normal output, or after an idle period when the
            // connection produced no output at all.
            let idle = self.last_output_at.elapsed() > Duration::from_millis(400);
            if (saw_data && !password_answered) || (idle && !password_answered) {
                self.sent_initial = true;
                let input = std::mem::take(&mut self.initial_input);
                self.write_raw(&input);
            }
        }
        (output, events)
    }

    /// Login scripts that do not wait for output are sent once connected.
    pub fn execute_unconditional_scripts(&mut self) {
        for reply in self.scripts.execute_unconditional() {
            self.write_raw(&reply);
        }
    }

    pub fn prompt_if_needed(&mut self) -> Vec<u8> {
        self.stream.prompt_if_needed()
    }

    pub fn resize(&mut self, columns: u16, rows: u16) {
        if let Some(backend) = self.backend.as_mut() {
            backend.resize(columns.max(2), rows.max(1));
        }
    }

    pub fn close(&mut self) {
        if let Some(backend) = self.backend.as_mut() {
            backend.close();
        }
        self.open = false;
    }

    pub fn is_open(&self) -> bool {
        self.open && self.backend.as_ref().is_some_and(|backend| backend.is_open())
    }

    pub fn pid(&self) -> Option<u32> {
        self.backend.as_ref().and_then(|backend| backend.pid())
    }

    pub fn cwd(&self) -> Option<PathBuf> {
        self.backend.as_ref().and_then(|backend| backend.cwd())
    }

    pub fn backend(&mut self) -> Option<&mut Box<dyn SessionBackend>> {
        self.backend.as_mut()
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct RecordingBackend {
        written: Arc<Mutex<Vec<u8>>>,
    }

    impl SessionBackend for RecordingBackend {
        fn write(&mut self, data: &[u8]) -> io::Result<()> {
            self.written.lock().unwrap().extend_from_slice(data);
            Ok(())
        }

        fn resize(&mut self, _columns: u16, _rows: u16) {}

        fn close(&mut self) {}

        fn is_open(&self) -> bool {
            true
        }
    }

    #[test]
    fn saved_password_answers_first_prompt_only() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let (emitter, rx) = session_channel();
        let backend = RecordingBackend { written: written.clone() };
        let mut session = SessionHandle::new(
            SessionKind::Ssh,
            Box::new(backend),
            rx,
            InputProcessor::new("backspace"),
            NewlineOptions::default(),
            &[],
            Vec::new(),
        );
        session.set_saved_password("s3cret".into());

        emitter.data(b"user@host's pass");
        session.poll_output();
        assert!(written.lock().unwrap().is_empty());

        emitter.data(b"word: ");
        session.poll_output();
        assert_eq!(&written.lock().unwrap()[..], b"s3cret\r");

        emitter.data(b"password: ");
        session.poll_output();
        assert_eq!(&written.lock().unwrap()[..], b"s3cret\r");
    }
}
