#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod backends;
mod core;
mod platform;
mod plugins;
mod terminal;
mod ui;

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Path of the current run's log file, used by the panic hook.
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

fn main() -> eframe::Result<()> {
    let cli = match app::CliOptions::parse(std::env::args().skip(1)) {
        Ok(cli) => cli,
        Err(error) => {
            eprintln!("{error}\n\n{}", app::CliOptions::help_text());
            std::process::exit(2);
        }
    };
    if cli.help {
        print!("{}", app::CliOptions::help_text());
        return Ok(());
    }
    if cli.version {
        println!("TabiR {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let config_path = core::config::resolve_config_path(cli.config.as_deref(), cli.portable);
    let log_path = init_logging(&config_path);

    let mut last_error = None;
    for renderer in preferred_renderers() {
        log::info!("starting with the {renderer:?} renderer");
        match run_app(renderer, cli.clone(), config_path.clone()) {
            Ok(()) => return Ok(()),
            Err(error) => {
                log::error!("{renderer:?} renderer failed: {error}");
                last_error = Some(error);
            }
        }
    }

    let detail = last_error
        .as_ref()
        .map(|error| error.to_string())
        .unwrap_or_else(|| "no usable graphics backend".into());
    let log_hint = log_path
        .as_deref()
        .map(|path| format!("\n\nDetails were written to:\n{}", path.display()))
        .unwrap_or_default();
    show_error_dialog(&format!(
        "TabiR could not create its window.\n\n{detail}{log_hint}"
    ));
    match last_error {
        Some(error) => Err(error),
        None => std::process::exit(1),
    }
}

fn run_app(
    renderer: eframe::Renderer,
    cli: app::CliOptions,
    config_path: PathBuf,
) -> eframe::Result<()> {
    // wgpu defaults to MemoryHints::Performance, which reserves large staging
    // and suballocation chunks. TabiR is not GPU-bound; prefer a smaller
    // device memory footprint, especially on Windows/DX12.
    let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        let make_descriptor = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut descriptor = make_descriptor(adapter);
            descriptor.memory_hints = eframe::egui_wgpu::wgpu::MemoryHints::MemoryUsage;
            descriptor
        });
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .unwrap_or_else(|error| {
            log::warn!("Could not load the application icon: {error}");
            egui::IconData::default()
        });
    let options = eframe::NativeOptions {
        renderer,
        wgpu_options,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([480.0, 280.0])
            .with_title("TabiR")
            .with_app_id("tabir")
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "TabiR",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::TabirApp::new(
                cc,
                cli.clone(),
                config_path.clone(),
            )))
        }),
    )
}

/// Windows defaults to wgpu/DX12 because OpenGL is frequently unavailable or
/// broken in remote sessions and virtual machines. Other platforms default to
/// glow. `TABIR_RENDERER=glow|wgpu` overrides the choice.
fn preferred_renderers() -> Vec<eframe::Renderer> {
    let requested = std::env::var("TABIR_RENDERER")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let native = if cfg!(windows) {
        eframe::Renderer::Wgpu
    } else {
        eframe::Renderer::Glow
    };
    let fallback = if cfg!(windows) {
        eframe::Renderer::Glow
    } else {
        eframe::Renderer::Wgpu
    };
    match requested.as_str() {
        "wgpu" => vec![eframe::Renderer::Wgpu],
        "glow" => vec![eframe::Renderer::Glow],
        _ => vec![native, fallback],
    }
}

fn init_logging(config_path: &Path) -> Option<PathBuf> {
    let dir = config_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let _ = std::fs::create_dir_all(dir);
    let log_path = dir.join("tabir.log");
    let _ = LOG_PATH.set(log_path.clone());

    if std::fs::metadata(&log_path)
        .map(|metadata| metadata.len() > 5 * 1024 * 1024)
        .unwrap_or(false)
    {
        let _ = std::fs::remove_file(&log_path);
    }

    let mut builder =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"));
    if let Ok(file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        builder.target(env_logger::Target::Pipe(Box::new(LogTee { file })));
    }
    if builder.try_init().is_err() {
        // A logger may already be installed when running under a test harness.
    }

    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|location| {
                format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                )
            })
            .unwrap_or_else(|| "<unknown>".into());
        let message = format!(
            "panic at {location}: {info}\nbacktrace:\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        log::error!("{message}");
        if let Some(path) = LOG_PATH.get() {
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(file, "{message}\n");
                let _ = file.flush();
            }
        }
    }));

    Some(log_path)
}

struct LogTee {
    file: std::fs::File,
}

impl Write for LogTee {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // A release build has no console; ignore stderr failures there.
        let _ = io::stderr().write_all(buf);
        self.file.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let _ = io::stderr().flush();
        self.file.flush()
    }
}

fn show_error_dialog(message: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let wide = |text: &str| -> Vec<u16> {
            text.encode_utf16().chain(std::iter::once(0)).collect()
        };
        let message = wide(message);
        let title = wide("TabiR");
        unsafe {
            MessageBoxW(0, message.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }
    #[cfg(not(windows))]
    eprintln!("{message}");
}