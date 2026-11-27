//! Serial port sessions.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serial2::{CharSize, FlowControl, Parity, SerialPort, StopBits};

use crate::core::profiles::SerialOptions;
use crate::terminal::processing::{InputProcessor, NewlineOptions};
use crate::terminal::session::{
    session_channel, SessionBackend, SessionHandle, SessionKind,
};

struct SerialBackend {
    writer: SerialPort,
    stop: Arc<AtomicBool>,
    open: bool,
    slow_send: bool,
}

impl SessionBackend for SerialBackend {
    fn write(&mut self, data: &[u8]) -> std::io::Result<()> {
        if self.slow_send {
            for byte in data {
                self.writer.write(&[*byte])?;
                self.writer.flush()?;
            }
            Ok(())
        } else {
            self.writer.write(data)?;
            self.writer.flush()
        }
    }

    fn resize(&mut self, _columns: u16, _rows: u16) {}

    fn close(&mut self) {
        self.open = false;
        self.stop.store(true, Ordering::Relaxed);
    }

    fn is_open(&self) -> bool {
        self.open && !self.stop.load(Ordering::Relaxed)
    }
}

pub fn spawn(options: &SerialOptions) -> Result<SessionHandle> {
    let Some(port_name) = options.port.as_deref().filter(|port| !port.trim().is_empty()) else {
        bail!("No serial port is selected for this profile");
    };
    let baudrate = options.baudrate.unwrap_or(115200);

    let mut port = SerialPort::open(port_name, baudrate)
        .with_context(|| format!("Could not open serial port {port_name}"))?;

    let char_size = CharSize::try_from(options.databits)
        .map_err(|err| anyhow::anyhow!("Invalid data bits {}: {err}", options.databits))?;
    let mut settings = port
        .get_configuration()
        .context("Could not read serial port settings")?;
    settings.set_baud_rate(baudrate)?;
    settings.set_char_size(char_size);
    settings.set_stop_bits(if options.stopbits >= 2 {
        StopBits::Two
    } else {
        StopBits::One
    });
    settings.set_parity(match options.parity.as_str() {
        "odd" => Parity::Odd,
        "even" => Parity::Even,
        _ => Parity::None,
    });
    settings.set_flow_control(if options.rtscts {
        FlowControl::RtsCts
    } else if options.xon || options.xoff || options.xany {
        FlowControl::XonXoff
    } else {
        FlowControl::None
    });
    port.set_configuration(&settings)
        .context("Could not configure the serial port")?;
    port.set_read_timeout(Duration::from_millis(100))
        .context("Could not configure the serial port")?;

    let reader = port.try_clone().context("Could not clone serial port")?;
    let writer = port;
    let stop = Arc::new(AtomicBool::new(false));

    let (emitter, rx) = session_channel();
    {
        let emitter = emitter.clone();
        let stop = stop.clone();
        thread::Builder::new()
            .name("tabir-serial-reader".into())
            .spawn(move || {
                let mut buffer = vec![0u8; 8192];
                loop {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    match reader.read(&mut buffer) {
                        Ok(0) => continue,
                        Ok(count) => emitter.data(&buffer[..count]),
                        Err(err)
                            if matches!(
                                err.kind(),
                                std::io::ErrorKind::WouldBlock
                                    | std::io::ErrorKind::TimedOut
                                    | std::io::ErrorKind::Interrupted
                            ) => {}
                        Err(err) => {
                            emitter.service(format!("Serial port error: {err}"));
                            break;
                        }
                    }
                }
                emitter.closed(None);
            })
            .expect("spawn serial reader");
    }

    let backend = SerialBackend {
        writer,
        stop,
        open: true,
        slow_send: options.slow_send,
    };
    let mut session = SessionHandle::new(
        SessionKind::Serial,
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
    session
        .service_messages
        .push(format!("Connected to {port_name} at {baudrate} baud"));
    session.execute_unconditional_scripts();
    Ok(session)
}